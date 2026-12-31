//! Modemle konuşma: UPnP IGD 1 ve 2.
//!
//! Yerel ağdaki herkes modemmiş gibi yanıt verebilir. Bu yüzden yalnızca aynı ağdaki, yanıtı
//! gönderenin kendi adresindeki sayfalara gidilir; yönlendirme izlenmez, boy ve süre sınırlıdır.

use std::{
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    time::Duration,
};

use futures_util::future::join_all;
use reqwest::Url;
use tokio::{net::UdpSocket, time::Instant};

use crate::card::Card;

/// Bir aramada dinlenecek en çok cihaz.
const DEVICES: usize = 8;
const PAGE: usize = 256 * 1024;
const PATIENCE: Duration = Duration::from_secs(5);

const TARGETS: [&str; 4] = [
    "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
    "urn:schemas-upnp-org:device:InternetGatewayDevice:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];

#[derive(Clone, Debug)]
pub struct Modem {
    control: Url,
    service: String,
    /// Bu modeme giden kartımızın adresi.
    pub local: Ipv4Addr,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    /// Modem yanıt vermedi ya da anlaşılmaz bir şey söyledi.
    Lost,
    /// UPnP hata kodu.
    Code(u32),
}

/// Modemdeki bir yönlendirme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub client: String,
    pub port: u16,
    pub enabled: bool,
    pub label: String,
}

// ---- XML ----

#[derive(Debug, PartialEq)]
enum Piece<'a> {
    Open(&'a str),
    Close(&'a str),
    Text(String),
}

/// Belgeyi parçalar. Varlık tanımlayan belge hiç okunmaz; yalnız XML'in beş hazır varlığı çözülür.
fn pieces(xml: &str) -> Vec<Piece<'_>> {
    let mut found = Vec::new();
    if xml.contains("<!DOCTYPE") || xml.contains("<!ENTITY") {
        return found;
    }
    let mut rest = xml;
    while let Some(at) = rest.find('<') {
        let text = rest[..at].trim();
        if !text.is_empty() {
            found.push(Piece::Text(plain(text)));
        }
        rest = &rest[at..];
        let (skip, end) = if rest.starts_with("<!--") {
            (4, "-->")
        } else if rest.starts_with("<![CDATA[") {
            (9, "]]>")
        } else {
            (1, ">")
        };
        let Some(stop) = rest[skip..].find(end) else {
            break;
        };
        let inside = &rest[skip..skip + stop];
        rest = &rest[skip + stop + end.len()..];
        match skip {
            4 => continue,
            9 => {
                found.push(Piece::Text(inside.to_owned()));
                continue;
            }
            _ => {}
        }
        // `<u:Ad a="b"/>` → Ad
        let name = |tag: &'_ str| -> usize {
            tag.find(|c: char| c.is_whitespace() || c == '/')
                .unwrap_or(tag.len())
        };
        let local = |tag: &str| tag.find(':').map_or(0, |at| at + 1);
        if let Some(tag) = inside.strip_prefix('/') {
            let tag = tag.trim();
            found.push(Piece::Close(&tag[local(tag)..]));
        } else if !inside.starts_with(['?', '!']) {
            let tag = &inside[..name(inside)];
            let tag = &tag[local(tag)..];
            found.push(Piece::Open(tag));
            if inside.ends_with('/') {
                found.push(Piece::Close(tag));
            }
        }
    }
    found
}

fn plain(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Öğenin içindeki yazı. Öğe boşsa boş yazı.
fn value(pieces: &[Piece<'_>], name: &str) -> Option<String> {
    let at = pieces.iter().position(|p| *p == Piece::Open(name))?;
    match pieces.get(at + 1) {
        Some(Piece::Text(text)) => Some(text.clone()),
        _ => Some(String::new()),
    }
}

/// Tanım sayfasındaki port açabilen hizmetler: (tür, denetim adresi).
fn services(pieces: &[Piece<'_>]) -> Vec<(String, String)> {
    let starts = pieces
        .iter()
        .enumerate()
        .filter(|(_, piece)| **piece == Piece::Open("service"));
    let read = |(at, _)| {
        let inside = &pieces[at..];
        let end = inside.iter().position(|p| *p == Piece::Close("service"))?;
        let inside = &inside[..end];
        let kind = value(inside, "serviceType")?;
        let known = [
            "urn:schemas-upnp-org:service:WANIPConnection:",
            "urn:schemas-upnp-org:service:WANPPPConnection:",
        ];
        let version = known.iter().find_map(|start| kind.strip_prefix(start))?;
        // Tür, isteğin başlığına ve gövdesine yazılır.
        let good = !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit());
        good.then_some((kind.clone(), value(inside, "controlURL")?))
    };
    starts.filter_map(read).collect()
}

// ---- Arama ----

fn header<'a>(reply: &'a str, name: &str) -> Option<&'a str> {
    reply.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

/// Yalnızca yanıtı gönderenin kendi adresindeki sayfa.
fn own_page(address: &str, sender: Ipv4Addr) -> Option<Url> {
    let url = Url::parse(address).ok()?;
    let same = url.host_str()?.parse() == Ok(sender);
    let bare = url.username().is_empty() && url.password().is_none();
    (same && bare && url.scheme() == "http").then_some(url)
}

/// Aynı evdeki bir cihaz mı? Geri dönüş adresi gerçek kartlarda yoktur, testler kullanır.
fn trusted(card: &Card, sender: Ipv4Addr) -> bool {
    card.near(sender) && (sender.is_private() || card.address.is_loopback())
}

async fn search(card: &Card, target: SocketAddr, wait: Duration) -> Option<Vec<(Ipv4Addr, Url)>> {
    use socket2::{Domain, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, None).ok()?;
    socket
        .bind(&SocketAddr::from((card.address, 0)).into())
        .ok()?;
    // Arama öteki kartlardan, örneğin VPN'den çıkmasın.
    socket.set_multicast_if_v4(&card.address).ok()?;
    socket.set_multicast_ttl_v4(2).ok()?;
    socket.set_nonblocking(true).ok()?;
    let socket = UdpSocket::from_std(socket.into()).ok()?;
    let mut end = Instant::now() + wait;
    let mut again = Some(Instant::now());
    let mut round = 0;
    let mut found: Vec<(Ipv4Addr, Url)> = Vec::new();
    let mut buffer = [0; 2048];
    loop {
        // UDP kaybolabilir: iki kez sorulur.
        if again.is_some_and(|at| at <= Instant::now()) {
            for kind in TARGETS {
                let ask = format!(
                    "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\n\
                     MAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {kind}\r\n\r\n"
                );
                let _ = socket.send_to(ask.as_bytes(), target).await;
            }
            round += 1;
            again = (round < 2).then(|| Instant::now() + wait / 4);
        }
        let until = again.unwrap_or(end).min(end);
        match tokio::time::timeout_at(until, socket.recv_from(&mut buffer)).await {
            Err(_) if Instant::now() >= end => break,
            Err(_) => {}
            // Windows, kapalı porta giden paketin reddini burada bildirir.
            Ok(Err(_)) => tokio::time::sleep(Duration::from_millis(20)).await,
            Ok(Ok((size, SocketAddr::V4(from)))) => {
                let reply = String::from_utf8_lossy(&buffer[..size]);
                let page = header(&reply, "location").and_then(|page| own_page(page, *from.ip()));
                let known = |url: &Url| found.iter().any(|(_, old)| old == url);
                if let Some(page) = page
                    && reply.starts_with("HTTP/1.1 200")
                    && trusted(card, *from.ip())
                    && !known(&page)
                {
                    found.push((*from.ip(), page));
                    if found.len() == DEVICES {
                        break;
                    }
                    // Başka modem de varsa birlikte yanıtlar; bütün süreyi beklemeye gerek yok.
                    end = end.min(Instant::now() + wait / 3);
                }
            }
            Ok(Ok(_)) => {}
        }
    }
    Some(found)
}

pub struct Igd {
    client: reqwest::Client,
}

impl Igd {
    pub fn new() -> crate::Result<Self> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(PATIENCE)
            .user_agent("SliceGame UPnP/1.1")
            .build();
        Ok(Self {
            client: client.map_err(|e| format!("Modem istemcisi kurulamadı: {e}"))?,
        })
    }

    async fn read(&self, request: reqwest::RequestBuilder) -> Option<(bool, String)> {
        let mut reply = request.send().await.ok()?;
        let good = reply.status().is_success();
        let mut body = Vec::new();
        while let Some(chunk) = reply.chunk().await.ok()? {
            if body.len() + chunk.len() > PAGE {
                return None;
            }
            body.extend_from_slice(&chunk);
        }
        Some((good, String::from_utf8_lossy(&body).into_owned()))
    }

    /// Yanıt veren bütün modemler.
    pub async fn find(&self, cards: &[Card], target: SocketAddr, wait: Duration) -> Vec<Modem> {
        let look = |card: &Card| {
            let card = *card;
            async move {
                let pages = search(&card, target, wait).await.unwrap_or_default();
                let read = |(sender, page)| self.describe(card.address, sender, page);
                let modems = join_all(pages.into_iter().map(read)).await;
                modems.into_iter().flatten().collect::<Vec<_>>()
            }
        };
        let found = join_all(cards.iter().filter(|card| card.rank >= 0).map(look)).await;
        let mut all: Vec<Modem> = Vec::new();
        for modem in found.into_iter().flatten() {
            // Aynı ağa iki kartla (kablo ve Wi-Fi) bağlı olabiliriz.
            if !all.iter().any(|old| old.control == modem.control) {
                all.push(modem);
            }
        }
        all
    }

    async fn describe(&self, local: Ipv4Addr, sender: Ipv4Addr, page: Url) -> Vec<Modem> {
        let Some((true, text)) = self.read(self.client.get(page.clone())).await else {
            return Vec::new();
        };
        let pieces = pieces(&text);
        let base = value(&pieces, "URLBase").and_then(|base| own_page(&base, sender));
        let base = base.unwrap_or(page);
        let modem = |(service, control): (String, String)| {
            let control = base.join(&control).ok()?;
            Some(Modem {
                control: own_page(control.as_str(), sender)?,
                service,
                local,
            })
        };
        services(&pieces)
            .into_iter()
            .filter_map(modem)
            .take(4)
            .collect()
    }

    async fn call(
        &self,
        modem: &Modem,
        action: &str,
        arguments: &[(&str, &str)],
    ) -> Result<String, Fault> {
        let service = &modem.service;
        let inside: String = arguments
            .iter()
            .map(|(key, value)| format!("<{key}>{value}</{key}>"))
            .collect();
        let body = format!(
            "<?xml version=\"1.0\"?>\r\n<s:Envelope \
             xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
             <u:{action} xmlns:u=\"{service}\">{inside}</u:{action}></s:Body></s:Envelope>\r\n"
        );
        let request = self
            .client
            .post(modem.control.clone())
            .header("Content-Type", "text/xml; charset=\"utf-8\"")
            .header("SOAPAction", format!("\"{service}#{action}\""))
            .body(body);
        let (good, text) = self.read(request).await.ok_or(Fault::Lost)?;
        let pieces = pieces(&text);
        // Bazı modemler hatayı da 200 ile yollar.
        if let Some(code) = value(&pieces, "errorCode").and_then(|code| code.parse().ok()) {
            return Err(Fault::Code(code));
        }
        let answered = pieces.contains(&Piece::Open(&format!("{action}Response")));
        if good && answered {
            Ok(text)
        } else {
            Err(Fault::Lost)
        }
    }

    /// `Ok(None)`: modem internete bağlı değil ya da söylemiyor.
    pub async fn outside(&self, modem: &Modem) -> Result<Option<Ipv4Addr>, Fault> {
        match self.call(modem, "GetExternalIPAddress", &[]).await {
            Ok(text) => {
                let address = value(&pieces(&text), "NewExternalIPAddress");
                let address: Option<Ipv4Addr> = address.and_then(|text| text.parse().ok());
                Ok(address.filter(|address| !address.is_unspecified()))
            }
            Err(Fault::Code(_)) => Ok(None),
            Err(Fault::Lost) => Err(Fault::Lost),
        }
    }

    pub async fn rule(&self, modem: &Modem, port: u16, tcp: bool) -> Result<Option<Rule>, Fault> {
        let port = port.to_string();
        let key = [
            ("NewRemoteHost", ""),
            ("NewExternalPort", port.as_str()),
            ("NewProtocol", kind(tcp)),
        ];
        let found = self.call(modem, "GetSpecificPortMappingEntry", &key).await;
        match found {
            Ok(text) => read_rule(&text).map(Some).ok_or(Fault::Lost),
            Err(Fault::Code(714)) => Ok(None),
            Err(Fault::Lost) => Err(Fault::Lost),
            // Tek tek sormayı bilmeyen modemin bütün listesine bakılır.
            Err(Fault::Code(_)) => self.scan(modem, &port, tcp).await,
        }
    }

    async fn scan(&self, modem: &Modem, port: &str, tcp: bool) -> Result<Option<Rule>, Fault> {
        for index in 0..200 {
            let index = index.to_string();
            let key = [("NewPortMappingIndex", index.as_str())];
            let text = match self.call(modem, "GetGenericPortMappingEntry", &key).await {
                Ok(text) => text,
                Err(Fault::Code(_)) => return Ok(None),
                Err(Fault::Lost) => return Err(Fault::Lost),
            };
            let pieces = pieces(&text);
            let same = value(&pieces, "NewExternalPort").as_deref() == Some(port)
                && value(&pieces, "NewProtocol")
                    .is_some_and(|name| name.eq_ignore_ascii_case(kind(tcp)));
            if same {
                return read_rule(&text).map(Some).ok_or(Fault::Lost);
            }
        }
        Ok(None)
    }

    /// `seconds` 0 ise süresiz.
    pub async fn add(
        &self,
        modem: &Modem,
        port: u16,
        tcp: bool,
        label: &str,
        seconds: u32,
    ) -> Result<(), Fault> {
        let (port, client) = (port.to_string(), modem.local.to_string());
        let arguments = [
            ("NewRemoteHost", ""),
            ("NewExternalPort", port.as_str()),
            ("NewProtocol", kind(tcp)),
            ("NewInternalPort", port.as_str()),
            ("NewInternalClient", client.as_str()),
            ("NewEnabled", "1"),
            ("NewPortMappingDescription", label),
            ("NewLeaseDuration", &seconds.to_string()),
        ];
        let done = self.call(modem, "AddPortMapping", &arguments).await;
        done.map(|_| ())
    }

    pub async fn remove(&self, modem: &Modem, port: u16, tcp: bool) -> Result<(), Fault> {
        let port = port.to_string();
        let key = [
            ("NewRemoteHost", ""),
            ("NewExternalPort", port.as_str()),
            ("NewProtocol", kind(tcp)),
        ];
        match self.call(modem, "DeletePortMapping", &key).await {
            Ok(_) | Err(Fault::Code(714)) => Ok(()),
            Err(fault) => Err(fault),
        }
    }
}

fn kind(tcp: bool) -> &'static str {
    if tcp { "TCP" } else { "UDP" }
}

fn read_rule(text: &str) -> Option<Rule> {
    let pieces = pieces(text);
    let enabled = value(&pieces, "NewEnabled").unwrap_or_default();
    Some(Rule {
        client: value(&pieces, "NewInternalClient")?,
        port: value(&pieces, "NewInternalPort")?.parse().ok()?,
        enabled: !["0", "false", "no"].contains(&enabled.to_lowercase().as_str()),
        label: value(&pieces, "NewPortMappingDescription").unwrap_or_default(),
    })
}

/// Aramanın gerçek adresi: evdeki bütün UPnP cihazları.
pub const EVERYONE: SocketAddr =
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900));

/// İnternetten ulaşılamayan adres: modem de bir başkasının arkasındadır.
pub fn behind_another(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        // Sağlayıcının ortak adresleri (CGNAT) ve DS-Lite.
        || (a == 100 && (64..128).contains(&b))
        || (a, b, c) == (192, 0, 0)
        || (a == 198 && (b == 18 || b == 19))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_are_read_with_care() {
        let page = r#"<?xml version="1.0"?><root xmlns="urn:x"><!-- <service> --><device><serviceList>
            <service><serviceType>urn:schemas-upnp-org:service:Layer3Forwarding:1</serviceType>
              <controlURL>/l3</controlURL></service>
            <service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:2</serviceType>
              <eventSubURL/><controlURL>/ctl?a=1&amp;b=2</controlURL></service>
            <service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1"&gt;</serviceType>
              <controlURL>/kotu</controlURL></service></serviceList></device></root>"#;
        let kind = "urn:schemas-upnp-org:service:WANIPConnection:2";
        assert_eq!(
            services(&pieces(page)),
            [(kind.to_owned(), "/ctl?a=1&b=2".to_owned())]
        );
        let bomb = format!("<!DOCTYPE a [<!ENTITY b \"c\">]>{page}");
        assert!(pieces(&bomb).is_empty());
        for broken in [
            "<", "<a", "<a><b", "</", "<>", "<!--", "ç<ö:ü", "< a>", "<:>",
        ] {
            let _ = pieces(broken);
        }
    }

    #[test]
    fn only_the_senders_own_page_is_opened() {
        let modem = Ipv4Addr::new(192, 168, 1, 1);
        assert!(own_page("http://192.168.1.1:5000/a.xml", modem).is_some());
        for page in [
            "http://192.168.1.2/a.xml",
            "http://ornek.com/a.xml",
            "https://192.168.1.1/a.xml",
            "file:///etc/passwd",
            "http://a:b@192.168.1.1/a.xml",
            "http://192.168.1.1@ornek.com/",
        ] {
            assert!(own_page(page, modem).is_none(), "{page}");
        }
        let card = Card {
            address: Ipv4Addr::new(192, 168, 1, 20),
            prefix: 24,
            rank: 0,
        };
        assert!(trusted(&card, modem));
        assert!(!trusted(&card, Ipv4Addr::new(192, 168, 2, 1)));
        let open = Card { prefix: 0, ..card };
        assert!(!trusted(&open, Ipv4Addr::new(8, 8, 8, 8)));
    }

    #[test]
    fn shared_addresses_are_known() {
        for (address, shared) in [
            ("100.64.0.1", true),
            ("100.127.255.1", true),
            ("100.128.0.1", false),
            ("192.168.1.2", true),
            ("10.0.0.5", true),
            ("192.0.0.2", true),
            ("88.230.1.2", false),
        ] {
            assert_eq!(
                behind_another(address.parse().unwrap()),
                shared,
                "{address}"
            );
        }
    }
}

//! Sahte modem: UPnP araması, tanım sayfası ve port kuralları. Yalnız bu bilgisayarda dinler.
#![allow(dead_code)]

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Router,
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use slice_service::{card::Card, gate::Net};
use tokio::net::{TcpListener, UdpSocket};

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub port: u16,
    pub kind: String,
    pub client: String,
    pub label: String,
    pub lease: u32,
}

pub struct Mind {
    pub rules: Vec<Rule>,
    pub outside: String,
    /// 725: süreli kira yok.
    pub permanent_only: bool,
    /// Her açma isteğine bu hata.
    pub refuse: Option<u32>,
    /// Fişi çekik.
    pub off: bool,
    pub adds: usize,
}

#[derive(Clone)]
pub struct Modem {
    pub mind: Arc<Mutex<Mind>>,
    pub page: String,
}

pub fn here() -> Vec<Card> {
    vec![Card {
        address: Ipv4Addr::LOCALHOST,
        prefix: 8,
        rank: 0,
    }]
}

fn field(body: &str, name: &str) -> String {
    let start = format!("<{name}>");
    let rest = body.split_once(&start).map_or("", |(_, rest)| rest);
    rest.split_once("</").map_or("", |(v, _)| v).to_owned()
}

impl Modem {
    pub async fn new(outside: &str) -> Self {
        let mind = Arc::new(Mutex::new(Mind {
            rules: Vec::new(),
            outside: outside.into(),
            permanent_only: false,
            refuse: None,
            off: false,
            adds: 0,
        }));
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let page = format!("http://{}/tanim.xml", listener.local_addr().unwrap());
        let modem = Self { mind, page };
        let own = modem.clone();
        let router = Router::new().fallback(move |request: Request| {
            let own = own.clone();
            async move {
                let action = request.headers().get("SOAPAction").cloned();
                let body = axum::body::to_bytes(request.into_body(), 1 << 16).await;
                let body = String::from_utf8(body.unwrap().to_vec()).unwrap();
                own.answer(action.as_ref().map(|a| a.to_str().unwrap()), &body)
            }
        });
        tokio::spawn(async move { axum::serve(listener, router).await });
        modem
    }

    pub fn rules(&self) -> Vec<Rule> {
        self.mind.lock().unwrap().rules.clone()
    }

    pub fn change(&self, change: impl FnOnce(&mut Mind)) {
        change(&mut self.mind.lock().unwrap());
    }

    fn answer(&self, action: Option<&str>, body: &str) -> Response {
        let mut mind = self.mind.lock().unwrap();
        if mind.off {
            return StatusCode::NOT_FOUND.into_response();
        }
        let service = "urn:schemas-upnp-org:service:WANIPConnection:1";
        let Some(action) = action else {
            return format!(
                "<?xml version=\"1.0\"?><root><device><serviceList><service>\
                 <serviceType>{service}</serviceType><controlURL>/ctl</controlURL>\
                 </service></serviceList></device></root>"
            )
            .into_response();
        };
        let action = action.trim_matches('"').rsplit('#').next().unwrap();
        let fault = |code: u32| {
            let text = format!(
                "<s:Envelope><s:Body><s:Fault><detail><UPnPError><errorCode>{code}</errorCode>\
                 </UPnPError></detail></s:Fault></s:Body></s:Envelope>"
            );
            (StatusCode::INTERNAL_SERVER_ERROR, text).into_response()
        };
        let port: u16 = field(body, "NewExternalPort").parse().unwrap_or(0);
        let kind = field(body, "NewProtocol");
        let at = (mind.rules.iter()).position(|rule| rule.port == port && rule.kind == kind);
        let inside = match action {
            "GetExternalIPAddress" => format!(
                "<NewExternalIPAddress>{}</NewExternalIPAddress>",
                mind.outside
            ),
            "GetSpecificPortMappingEntry" => match at {
                None => return fault(714),
                Some(at) => {
                    let rule = &mind.rules[at];
                    format!(
                        "<NewInternalPort>{}</NewInternalPort><NewInternalClient>{}\
                         </NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>\
                         {}</NewPortMappingDescription><NewLeaseDuration>{}</NewLeaseDuration>",
                        rule.port, rule.client, rule.label, rule.lease
                    )
                }
            },
            "AddPortMapping" => {
                mind.adds += 1;
                let lease = field(body, "NewLeaseDuration").parse().unwrap();
                let client = field(body, "NewInternalClient");
                if let Some(code) = mind.refuse {
                    return fault(code);
                }
                if mind.permanent_only && lease != 0 {
                    return fault(725);
                }
                if let Some(at) = at {
                    if mind.rules[at].client != client {
                        return fault(718);
                    }
                    mind.rules.remove(at);
                }
                mind.rules.push(Rule {
                    port,
                    kind,
                    client,
                    label: field(body, "NewPortMappingDescription"),
                    lease,
                });
                String::new()
            }
            "DeletePortMapping" => match at {
                None => return fault(714),
                Some(at) => {
                    mind.rules.remove(at);
                    String::new()
                }
            },
            other => panic!("{other}"),
        };
        format!(
            "<s:Envelope><s:Body><u:{action}Response xmlns:u=\"{service}\">{inside}\
             </u:{action}Response></s:Body></s:Envelope>"
        )
        .into_response()
    }
}

/// Aramaya verilen sayfalarla yanıt verir.
pub async fn network(pages: Vec<String>) -> Net {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let search: SocketAddr = socket.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buffer = [0; 1024];
        while let Ok((size, from)) = socket.recv_from(&mut buffer).await {
            assert!(buffer[..size].starts_with(b"M-SEARCH * HTTP/1.1\r\n"));
            for page in &pages {
                let reply = format!("HTTP/1.1 200 OK\r\nLocation: {page}\r\nST: x\r\n\r\n");
                let _ = socket.send_to(reply.as_bytes(), from).await;
            }
        }
    });
    Net {
        search,
        cards: here,
        wait: Duration::from_millis(400),
        look: Duration::from_millis(100),
        check: Duration::from_millis(300),
    }
}

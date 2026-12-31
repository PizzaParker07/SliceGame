//! Rust sunucusunun ayarları.
//!
//! Oyun konsoldan verilen ayarı saklamaz, yeniden başlatınca unutur; burada saklanıp her açılışta
//! yeniden verilir. Komut satırı `server.cfg`'den üstündür ama `env.daylength`'i yok sayar, o
//! yüzden açılış bitince hepsi konsoldan da yazılır. İkisi de gerçek sunucuda denendi.

use std::sync::Arc;

use slice_proto::{Event, Game, Reply, RustSettings, ServerId, State};

use crate::{
    Result, modrinth, rustplus,
    service::{Instance, Record, Service, not_restoring},
};

const NO_DESCRIPTION: &str = "No server description has been provided.";
const LONGEST_TEXT: usize = 1000;
const LONGEST_LINK: usize = 500;

/// Dolu alanlar: oyundaki adı ve değeri.
pub fn values(settings: &RustSettings) -> Vec<(&'static str, String)> {
    let texts = [
        ("server.description", &settings.description),
        ("server.headerimage", &settings.header_image),
        ("server.logoimage", &settings.logo_image),
        ("server.url", &settings.website),
    ];
    let switches = [
        ("server.pve", settings.pve),
        ("env.progresstime", settings.time_passes),
        ("decay.upkeep", settings.upkeep),
        ("server.radiation", settings.radiation),
        ("server.events", settings.events),
    ];
    let numbers = [
        ("env.daylength", settings.day_minutes),
        ("server.idlekick", settings.idle_kick_minutes),
        ("relationshipmanager.maxteamsize", settings.max_team),
        ("server.saveinterval", settings.save_seconds),
    ];
    let texts = texts.map(|(name, value)| (name, value.as_deref().map(escape)));
    let switches = switches.map(|(name, value)| (name, value.map(|on| on.to_string())));
    let numbers = numbers.map(|(name, value)| (name, value.map(|n| n.to_string())));
    let decay = ("decay.scale", settings.decay.map(|scale| scale.to_string()));
    let all = texts.into_iter().chain(switches).chain(numbers);
    all.chain([decay])
        .filter_map(|(name, value)| Some((name, value?)))
        .collect()
}

/// Komut satırında ve konsolda tırnak içinde duracak yazı. Oyun `"` işaretini ayraç sayar; satır
/// sonu `\n` diye yazılır.
fn escape(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\\', "/");
    let text = text.replace('"', "'").replace('\n', "\\n");
    text.chars().filter(|c| !c.is_control()).collect()
}

fn unescape(text: &str) -> String {
    text.replace("\\n", "\n").replace("\\\"", "\"")
}

/// Oyunun `server.pve: "True"` biçimindeki yanıtındaki değer.
fn value<'a>(name: &str, answer: &'a str) -> Option<&'a str> {
    let rest = answer.trim_end().strip_prefix(name)?;
    rest.strip_prefix(": \"")?.strip_suffix('"')
}

fn read(settings: &mut RustSettings, name: &str, value: &str) {
    let switch = || match value {
        "True" => Some(true),
        "False" => Some(false),
        _ => None,
    };
    let number = || {
        value
            .parse::<f32>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.0)
    };
    let whole = || number().map(|n| n.round() as u32);
    let text = || Some(unescape(value));
    match name {
        // Oyun boş açıklama yerine bunu söylüyor.
        "server.description" if value == NO_DESCRIPTION => {
            settings.description = Some(String::new());
        }
        "server.description" => settings.description = text(),
        "server.headerimage" => settings.header_image = text(),
        "server.logoimage" => settings.logo_image = text(),
        "server.url" => settings.website = text(),
        "server.pve" => settings.pve = switch(),
        "env.progresstime" => settings.time_passes = switch(),
        "decay.upkeep" => settings.upkeep = switch(),
        "server.radiation" => settings.radiation = switch(),
        "server.events" => settings.events = switch(),
        "env.daylength" => settings.day_minutes = whole(),
        "server.idlekick" => settings.idle_kick_minutes = whole(),
        "relationshipmanager.maxteamsize" => settings.max_team = whole(),
        "server.saveinterval" => settings.save_seconds = whole(),
        "decay.scale" => settings.decay = number(),
        _ => {}
    }
}

/// Bütün alanların adları.
pub fn names() -> Vec<&'static str> {
    let full = RustSettings {
        description: Some(String::new()),
        header_image: Some(String::new()),
        website: Some(String::new()),
        pve: Some(false),
        time_passes: Some(false),
        upkeep: Some(false),
        radiation: Some(false),
        events: Some(false),
        day_minutes: Some(1),
        idle_kick_minutes: Some(0),
        max_team: Some(0),
        decay: Some(0.0),
        logo_image: Some(String::new()),
        save_seconds: Some(600),
        ..RustSettings::default()
    };
    values(&full).into_iter().map(|(name, _)| name).collect()
}

/// Yalnız açılışta verilen ayarlar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub only_here: bool,
    /// Rust+ portu; kapalıysa `None`.
    pub plus: Option<u16>,
    pub extra: String,
}

impl Opened {
    pub fn of(record: &Record) -> Self {
        Self {
            only_here: only_here(record),
            plus: rustplus::wanted(record),
            extra: record.extra.clone(),
        }
    }
}

/// Sunucuya yalnız bu bilgisayardan mı girilsin?
pub fn only_here(record: &Record) -> bool {
    record.rust.only_here == Some(true)
}

/// `top`'un dolu alanları `base`'in üstüne.
pub fn over(base: &RustSettings, top: &RustSettings) -> RustSettings {
    let (base, top) = (base.clone(), top.clone());
    RustSettings {
        description: top.description.or(base.description),
        header_image: top.header_image.or(base.header_image),
        website: top.website.or(base.website),
        pve: top.pve.or(base.pve),
        time_passes: top.time_passes.or(base.time_passes),
        upkeep: top.upkeep.or(base.upkeep),
        radiation: top.radiation.or(base.radiation),
        events: top.events.or(base.events),
        day_minutes: top.day_minutes.or(base.day_minutes),
        idle_kick_minutes: top.idle_kick_minutes.or(base.idle_kick_minutes),
        max_team: top.max_team.or(base.max_team),
        decay: top.decay.or(base.decay),
        only_here: top.only_here.or(base.only_here),
        logo_image: top.logo_image.or(base.logo_image),
        save_seconds: top.save_seconds.or(base.save_seconds),
        rust_plus: top.rust_plus.or(base.rust_plus),
        rust_plus_port: top.rust_plus_port.or(base.rust_plus_port),
    }
}

/// Oyuna ya da oyunculara verilecek adres.
pub fn check_link(link: &str) -> Result<()> {
    let web = link.starts_with("https://") || link.starts_with("http://");
    let odd = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\\');
    if !web || link.contains(odd) || link.len() > LONGEST_LINK {
        return Err("Adres http:// ya da https:// ile başlamalı, boşluk içermemeli.".into());
    }
    Ok(())
}

fn check(change: &RustSettings) -> Result<()> {
    let long = |text: &Option<String>, most| {
        (text.as_ref()).is_some_and(|text| text.chars().count() > most)
    };
    if long(&change.description, LONGEST_TEXT) {
        return Err(format!("Açıklama en çok {LONGEST_TEXT} karakter olabilir."));
    }
    let links = [&change.header_image, &change.logo_image, &change.website];
    for link in links.into_iter().flatten().filter(|link| !link.is_empty()) {
        check_link(link)?;
    }
    if (change.save_seconds).is_some_and(|n| !(60..=3600).contains(&n)) {
        return Err("Dünya 1 ile 60 dakika arasında bir kaydedilebilir.".into());
    }
    if (change.rust_plus_port).is_some_and(|port| !rustplus::PORTS.contains(&port)) {
        return Err("Rust+ portu 10000 ile 65535 arasında olmalı.".into());
    }
    if change.day_minutes.is_some_and(|n| !(1..=1440).contains(&n)) {
        return Err("Bir gün 1 ile 1440 dakika arasında sürebilir.".into());
    }
    if change.idle_kick_minutes.is_some_and(|n| n > 1440) {
        return Err("Boşta kalma süresi en çok 1440 dakika olabilir.".into());
    }
    if change.max_team.is_some_and(|n| n > 1000) {
        return Err("Takım en çok 1000 kişi olabilir.".into());
    }
    if (change.decay).is_some_and(|n| !n.is_finite() || !(0.0..=100.0).contains(&n)) {
        return Err("Çürüme hızı 0 ile 100 arasında olmalı.".into());
    }
    Ok(())
}

impl Service {
    /// Açıksa oyundan okunur; kapalıysa verilenler ve son açılışta okunanlar.
    pub(crate) async fn rust_settings(&self, server: &ServerId) -> Result<Reply> {
        let instance = self.rust_only(server)?;
        if matches!(instance.lock().state, State::Running { .. }) {
            self.read_settings(&instance).await;
        }
        let (settings, restart) = known(&instance);
        Ok(Reply::RustSettings { settings, restart })
    }

    async fn read_settings(&self, instance: &Arc<Instance>) {
        let asks = names().into_iter().map(|name| async move {
            let answer = self.ask_rust(&instance.id, name.to_owned()).await.ok()?;
            Some((name, value(name, &answer)?.to_owned()))
        });
        let mut seen = RustSettings::default();
        for (name, value) in futures_util::future::join_all(asks).await.iter().flatten() {
            read(&mut seen, name, value);
        }
        let mut data = instance.lock();
        let seen = over(&data.record.rust_seen, &seen);
        if data.record.rust_seen != seen {
            data.record.rust_seen = seen;
            if let Err(e) = instance.save(&data.record) {
                eprintln!("{e}");
            }
        }
    }

    /// Hemen geçerli olur ve sonraki açılışlarda da verilir. [`Opened`]'dakiler yalnız açılışta.
    pub(crate) async fn set_rust(&self, server: &ServerId, change: RustSettings) -> Result<Reply> {
        check(&change)?;
        let instance = self.rust_only(server)?;
        let open = {
            let mut data = instance.lock();
            not_restoring(&data)?;
            data.record.rust = over(&data.record.rust, &change);
            // Kapalıyken de yeni hâli görünsün.
            data.record.rust_seen = over(&data.record.rust_seen, &change);
            instance.save(&data.record)?;
            matches!(data.state, State::Running { .. })
        };
        if open {
            let commands = values(&change).into_iter();
            let asks =
                commands.map(|(name, value)| self.ask_rust(server, format!("{name} \"{value}\"")));
            let failed = futures_util::future::join_all(asks).await;
            self.read_settings(&instance).await;
            if let Some(Err(e)) = failed.into_iter().find(Result::is_err) {
                return Err(format!("Ayar saklandı ama açık sunucuya uygulanamadı. {e}"));
            }
        }
        tell(&instance);
        Ok(Reply::Done)
    }

    /// Oyuncuların göreceği logo ya da kapak resmi, PNG. `None`: adres yok ya da resim açılmıyor.
    pub async fn look_picture(&self, server: &ServerId, logo: bool) -> Option<Vec<u8>> {
        const MOST: usize = 8 * 1024 * 1024;
        let instance = self.rust_only(server).ok()?;
        let settings = known(&instance).0;
        let url = if logo {
            settings.logo_image
        } else {
            settings.header_image
        }?;
        check_link(&url).ok()?;
        let reply = self.web().open(&url).await.ok()?;
        let bytes = modrinth::take(reply, MOST, "Resim çok büyük.").await.ok()?;
        let work = move || modrinth::small_png(&bytes, if logo { 256 } else { 512 }, 256);
        tokio::task::spawn_blocking(work).await.ok()?
    }

    /// Adı açık sunucuya da verir.
    pub(crate) fn rename_open_rust(&self, instance: &Arc<Instance>) {
        let name = {
            let data = instance.lock();
            let open = matches!(data.state, State::Running { .. });
            if instance.game != Game::Rust || !open {
                return;
            }
            crate::rustrun::quiet_name(&data.record.name)
        };
        let (service, server) = (self.clone(), instance.id.clone());
        tokio::spawn(async move {
            let command = format!("server.hostname \"{name}\"");
            let _ = service.ask_rust(&server, command).await;
        });
    }
}

/// Ayarları arayüze gönderir.
pub fn tell(instance: &Instance) {
    let (settings, restart) = known(instance);
    instance.send(Event::RustSettings {
        server: instance.id.clone(),
        settings,
        restart,
    });
}

/// Ayarlar ve yeniden başlatmayı bekleyen değişiklik var mı.
fn known(instance: &Instance) -> (RustSettings, bool) {
    let data = instance.lock();
    let open = matches!(data.state, State::Running { .. });
    let mut settings = if open {
        // Konsoldan elle değiştirilmiş olabilir: oyunun söylediği geçerlidir.
        over(&data.record.rust, &data.record.rust_seen)
    } else {
        over(&data.record.rust_seen, &data.record.rust)
    };
    settings.only_here = Some(only_here(&data.record));
    settings.rust_plus = Some(data.record.rust.rust_plus == Some(true));
    settings.rust_plus_port = Some(rustplus::port(&data.record));
    let running = open || matches!(data.state, State::Starting { .. });
    let restart =
        running && (data.opened.as_ref()).is_some_and(|now| *now != Opened::of(&data.record));
    (settings, restart)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_cannot_leave_its_quotes_and_comes_back() {
        let settings = RustSettings {
            description: Some("Bir\r\niki \"x\" +server.pve true \\".into()),
            ..RustSettings::default()
        };
        let sent = values(&settings);
        let wanted = "Bir\\niki 'x' +server.pve true /";
        assert_eq!(sent, [("server.description", wanted.to_owned())]);
        // Gerçek sunucunun yanıtı bu biçimde.
        let answer = format!("server.description: \"{wanted}\"");
        let mut back = RustSettings::default();
        let name = "server.description";
        read(&mut back, name, value(name, &answer).unwrap());
        assert_eq!(
            back.description.as_deref(),
            Some("Bir\niki 'x' +server.pve true /")
        );
    }

    #[test]
    fn every_field_makes_the_round_trip() {
        let settings = RustSettings {
            description: Some("a".into()),
            header_image: Some("https://a.b/c.png".into()),
            website: Some(String::new()),
            pve: Some(true),
            time_passes: Some(false),
            upkeep: Some(true),
            radiation: Some(false),
            events: Some(true),
            day_minutes: Some(45),
            idle_kick_minutes: Some(0),
            max_team: Some(4),
            decay: Some(0.5),
            logo_image: Some("https://a.b/l.png".into()),
            save_seconds: Some(300),
            ..RustSettings::default()
        };
        let mut back = RustSettings::default();
        for (name, sent) in values(&settings) {
            let shown = match sent.as_str() {
                "true" => "True".to_owned(),
                "false" => "False".to_owned(),
                other => other.to_owned(),
            };
            read(&mut back, name, &shown);
        }
        assert_eq!(back, settings);
        assert_eq!(names().len(), 14);
    }

    #[test]
    fn odd_values_are_refused() {
        let base = RustSettings::default;
        let bad = [
            RustSettings {
                header_image: Some("javascript:1".into()),
                ..base()
            },
            RustSettings {
                website: Some("https://a b".into()),
                ..base()
            },
            RustSettings {
                website: Some("https://a\" +rcon.ip 0.0.0.0".into()),
                ..base()
            },
            RustSettings {
                description: Some("a".repeat(1001)),
                ..base()
            },
            RustSettings {
                day_minutes: Some(0),
                ..base()
            },
            RustSettings {
                decay: Some(-1.0),
                ..base()
            },
            RustSettings {
                save_seconds: Some(5),
                ..base()
            },
            RustSettings {
                rust_plus_port: Some(80),
                ..base()
            },
            RustSettings {
                logo_image: Some("file:///etc/x.png".into()),
                ..base()
            },
            RustSettings {
                decay: Some(f32::NAN),
                ..base()
            },
        ];
        for bad in bad {
            assert!(check(&bad).is_err(), "{bad:?}");
        }
        let clear = RustSettings {
            website: Some(String::new()),
            ..base()
        };
        assert!(check(&clear).is_ok());
    }
}

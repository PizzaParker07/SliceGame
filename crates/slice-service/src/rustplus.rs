//! Rust+: oyunun telefon uygulaması.
//!
//! Kapalıyken oyuna `+app.port 1-` verilir, port hiç açılmaz (`-1` ise 1 numaralı portu açıyor;
//! ikisi de gerçek sunucuda denendi). Açıkken Facepunch'ın sunucusu porta internetten ulaşmayı
//! dener; ulaşamazsa oyun Rust+'ı o açılışta kapatır. Oyunun kendisi bundan etkilenmez.

use std::{sync::Arc, time::Duration};

use slice_proto::{LineKind, State};

use crate::{
    extra, rustset,
    service::{Instance, Record, Service},
};

/// Facepunch 10000'in altını kabul etmiyor.
pub const PORTS: std::ops::RangeInclusive<u16> = 10_000..=65_535;
const FAILED: &str = "Rust+ companion server connectivity test failed";
const UNREACHED: &str = "Could not establish a TCP connection to ";
const ASLEEP: &str = "Companion server is not enabled";

/// Oyunun da varsaydığı port.
pub fn port(record: &Record) -> u16 {
    let usual = record.port.saturating_add(67);
    let usual = if PORTS.contains(&usual) {
        usual
    } else {
        28_082
    };
    record.rust.rust_plus_port.unwrap_or(usual)
}

/// Açılacaksa portu. Yalnız bu bilgisayardan girilen sunucuda açılmaz.
pub fn wanted(record: &Record) -> Option<u16> {
    let on = record.rust.rust_plus == Some(true) && !rustset::only_here(record);
    on.then(|| port(record))
}

/// Oyunun Rust+ satırının konsoldaki karşılığı.
pub enum Told {
    Instead(String),
    /// İçinde ev adresi olan satır; yayında ya da ekran görüntüsünde görünmesin.
    Nothing,
}

pub fn read(line: &str, port: Option<u16>) -> Option<Told> {
    if line.starts_with(UNREACHED) {
        return Some(Told::Nothing);
    }
    line.starts_with(FAILED).then(|| {
        let port = port.map_or_else(String::new, |port| format!("{port} "));
        Told::Instead(format!(
            "Rust+ bu açılışta kapandı: Facepunch internetten {port}portuna (TCP) ulaşamadı. \
             Oyuna etkisi yok, telefon uygulaması bağlanamaz."
        ))
    })
}

impl Instance {
    pub fn show_companion(&self, reached: Option<bool>) {
        self.lock().companion = reached;
    }

    /// Açıldıktan sonra bir kez: anlaşılmayan ek parametreler ve Rust+'ın sonucu.
    fn open_with(&self) -> Option<rustset::Opened> {
        let data = self.lock();
        let running = matches!(data.state, State::Running { .. });
        data.opened.clone().filter(|_| running)
    }
}

impl Service {
    /// Sunucu açıkken çalışır; kapanınca çağıran bırakır.
    pub(crate) async fn after_rust_opens(self, instance: Arc<Instance>) {
        let opened = loop {
            if let Some(opened) = instance.open_with() {
                break opened;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        };
        for name in extra::names(&opened.extra) {
            let answer = self.ask_rust(&instance.id, name.clone()).await;
            let known = answer.is_ok_and(|answer| {
                answer
                    .to_lowercase()
                    .starts_with(&format!("{}:", name.to_lowercase()))
            });
            if !known {
                instance.say(
                    LineKind::Warn,
                    format!("Ek parametrelerdeki {name} oyunda yok, etkisi olmadı."),
                );
            }
        }
        if opened.plus.is_none() {
            return;
        }
        // Sonuç bir iki dakikada belli oluyor; ulaşılamadığını oyun kendisi yazar.
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_secs(15)).await;
            if instance.lock().companion.is_some() {
                return;
            }
            let answer = self.ask_rust(&instance.id, "app.info".into()).await;
            if answer.is_ok_and(|answer| !answer.starts_with(ASLEEP) && !answer.is_empty()) {
                instance.show_companion(Some(true));
                return;
            }
        }
    }

    /// Modem kapıyı sonradan açtı: oyun bir kez daha denesin.
    pub(crate) fn try_companion_again(&self, instance: &Arc<Instance>) {
        if instance.lock().companion != Some(false) {
            return;
        }
        instance.show_companion(None);
        let (service, instance) = (self.clone(), instance.clone());
        tokio::spawn(async move {
            let asked = service.ask_rust(&instance.id, "app.retry_initialize".into());
            let _ = asked.await;
            tokio::time::sleep(Duration::from_secs(60)).await;
            let answer = service.ask_rust(&instance.id, "app.info".into()).await;
            let up = answer.is_ok_and(|a| !a.starts_with(ASLEEP) && !a.is_empty());
            let mut data = instance.lock();
            if data.companion.is_none() && matches!(data.state, State::Running { .. }) {
                data.companion = Some(up);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 31 Aralık 2026'da gerçek Windows sunucusunun yazdıkları.
    #[test]
    fn a_failed_test_does_not_scare_or_leak() {
        let line = "Rust+ companion server connectivity test failed! Disabling Rust+ features.";
        let Some(Told::Instead(text)) = read(line, Some(28082)) else {
            panic!()
        };
        assert!(
            text.contains("28082") && text.contains("Oyuna etkisi yok"),
            "{text}"
        );
        let line = "Could not establish a TCP connection to 203.0.113.7:28082";
        assert!(matches!(read(line, None), Some(Told::Nothing)));
        assert!(read("Rust+ güzel", None).is_none());
    }
}

//! Yedek kopyalanırken oyunun dünyaya yazmasını durdurur:
//! `save-off` → `save-all flush` → (kopya) → `save-on`.
//!
//! [`Held`] düşünce kayıt yeniden açılır; yedek işi hata, iptal ya da panikle bitse de.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::sync::oneshot;

use crate::Result;

/// `save-off` ve `save-on` yanıtı için.
const REPLY: Duration = Duration::from_secs(30);
/// Büyük dünyanın diske yazılması dakikalar sürebilir.
const FLUSH: Duration = Duration::from_secs(15 * 60);
/// `flush` istenmeyen eski sürümde yanıt hemen gelir, yazma sonra sürer.
const SHORT: Duration = Duration::from_secs(2 * 60);

/// Dünya sabit. Düşürülünce kayıt geri açılır.
pub struct Held {
    broken: Arc<AtomicBool>,
    release: oneshot::Sender<()>,
    done: oneshot::Receiver<()>,
}

impl Held {
    /// Kopya sürerken dünya değişti ya da sunucu kapandı: kopya tutarsız olabilir.
    pub fn broken(&self) -> Arc<AtomicBool> {
        self.broken.clone()
    }

    /// Kaydı açar ve sunucunun yanıtını bekler.
    pub async fn release(self) {
        drop(self.release);
        let _ = tokio::time::timeout(REPLY * 2, self.done).await;
    }
}

pub type Asker = oneshot::Sender<Result<Held>>;

enum Stage {
    Off(Asker),
    Flush(Asker),
    Held,
    On,
    Done,
}

pub struct Hold {
    limit: Duration,
    stage: Stage,
    since: Instant,
    /// Kayıt bizden önce ya da bu sırada kullanıcı tarafından kapatıldı; açmak bize düşmez.
    users: bool,
    broken: Arc<AtomicBool>,
    released: Option<oneshot::Receiver<()>>,
    done: Option<oneshot::Sender<()>>,
}

/// Satır bizim yanıtımız mı ve ardından hangi komut yazılmalı?
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Next {
    pub ours: bool,
    pub command: Option<&'static str>,
}

const OFF: &str = "Automatic saving is now disabled";
const ON: &str = "Automatic saving is now enabled";

/// Kayıt açılıp kapandıysa yeni hâli. Oyun içinden yazılan `[Ad: ...]` biçiminde gelir.
pub fn saving(text: &str) -> Option<bool> {
    match crate::console::said(text) {
        ON => Some(true),
        OFF => Some(false),
        _ => None,
    }
}

impl Hold {
    /// `users`: kaydı kullanıcının kapattığı zaten biliniyor. Çağıran `save-off` yazar.
    pub fn new(asker: Asker, users: bool, now: Instant, flushes: bool) -> Self {
        Self {
            limit: if flushes { FLUSH } else { SHORT },
            stage: Stage::Off(asker),
            since: now,
            users,
            broken: Arc::default(),
            released: None,
            done: None,
        }
    }

    pub fn is_done(&self) -> bool {
        matches!(self.stage, Stage::Done)
    }

    pub fn line(&mut self, text: &str, now: Instant) -> Next {
        let ours = |command| Next {
            ours: true,
            command,
        };
        let already_off = text == "Saving is already turned off";
        match std::mem::replace(&mut self.stage, Stage::Done) {
            Stage::Off(asker) if text == OFF || already_off => {
                self.users |= already_off;
                self.stage = Stage::Flush(asker);
                self.since = now;
                return ours(Some("save-all flush"));
            }
            Stage::Flush(asker) if text == "Saved the game" => {
                let (release, released) = oneshot::channel();
                let (done, wait) = oneshot::channel();
                self.released = Some(released);
                self.done = Some(done);
                self.stage = Stage::Held;
                // Soran vazgeçtiyse `Held` burada düşer ve kayıt hemen açılır.
                let _ = asker.send(Ok(Held {
                    broken: self.broken.clone(),
                    release,
                    done: wait,
                }));
                return ours(None);
            }
            Stage::Flush(asker) if text.starts_with("Saving the game") => {
                self.stage = Stage::Flush(asker);
                return ours(None);
            }
            Stage::Flush(asker) if text.starts_with("Unable to save the game") => {
                let _ = asker.send(Err("Sunucu dünyayı kaydedemedi.".into()));
                return Next {
                    ours: false, // Bunu kullanıcı da görmeli.
                    command: self.turn_on(now),
                };
            }
            Stage::On if text == ON || text == "Saving is already turned on" => {
                self.done = None;
                return ours(None);
            }
            Stage::Flush(asker) if already_off => {
                // Kullanıcının `save-off`'u bizimkinden hemen önce işlenmiş.
                self.users = true;
                self.stage = Stage::Flush(asker);
                return ours(None);
            }
            stage => self.stage = stage,
        }
        if matches!(self.stage, Stage::Held)
            && (saving(text) == Some(true) || text == "Saved the game")
        {
            self.broken.store(true, Ordering::SeqCst);
        }
        if text == "Stopping the server" || text == "Stopping server" {
            self.broken.store(true, Ordering::SeqCst);
        }
        Next::default()
    }

    /// Kullanıcının konsola yazdığı.
    pub fn typed(&mut self, command: &str) {
        match command {
            "save-off" => self.users = true,
            "save-on" => self.users = false,
            _ => {}
        }
    }

    /// Yedek işi `Held`'i bırakınca döner. O aşamada değilse hiç dönmez.
    pub async fn released(&mut self) {
        match &mut self.released {
            Some(released) => {
                let _ = released.await;
            }
            None => std::future::pending().await,
        }
    }

    pub fn turn_on(&mut self, now: Instant) -> Option<&'static str> {
        self.released = None;
        if self.users {
            self.stage = Stage::Done;
            self.done = None;
            return None;
        }
        self.stage = Stage::On;
        self.since = now;
        Some("save-on")
    }

    /// Yanıt gelmediyse vazgeçer; `save-on` ise yanıt gelene kadar yinelenir.
    pub fn tick(&mut self, now: Instant) -> Option<&'static str> {
        let waited = now.duration_since(self.since);
        match &self.stage {
            Stage::Off(_) if waited > REPLY => {}
            Stage::Flush(_) if waited > self.limit => {}
            Stage::On if waited > REPLY => return self.turn_on(now),
            _ => return None,
        }
        self.refuse("Sunucu kayıt komutuna yanıt vermedi.");
        self.turn_on(now)
    }

    fn refuse(&mut self, reason: &str) {
        self.broken.store(true, Ordering::SeqCst);
        if let Stage::Off(asker) | Stage::Flush(asker) =
            std::mem::replace(&mut self.stage, Stage::Done)
        {
            let _ = asker.send(Err(reason.into()));
        }
    }

    /// Sunucu kapatılıyor: kayıt önce açılır, `stop` sonra yazılır.
    pub fn stop(mut self) -> Option<&'static str> {
        self.refuse("Sunucu kapandığı için yedek alınamadı.");
        (!self.users).then_some("save-on")
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        // Süreç bitti. Tamamlanmışsa kimse bakmıyordur.
        self.refuse("Sunucu kapandığı için yedek alınamadı.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn begin() -> (Hold, oneshot::Receiver<Result<Held>>, Instant) {
        let (send, receive) = oneshot::channel();
        let now = Instant::now();
        (Hold::new(send, false, now, true), receive, now)
    }

    fn held(first: &str) -> (Hold, Held, Instant) {
        let (mut hold, mut receive, now) = begin();
        assert_eq!(hold.line(first, now).command, Some("save-all flush"));
        assert!(
            hold.line("Saving the game (this may take a moment!)", now)
                .ours
        );
        assert!(hold.line("Saved the game", now).ours);
        let held = receive.try_recv().unwrap().unwrap();
        (hold, held, now)
    }

    #[tokio::test]
    async fn saving_returns_when_the_copy_is_dropped() {
        let (mut hold, copy, now) = held(OFF);
        let broken = copy.broken();
        drop(copy);
        hold.released().await;
        assert_eq!(hold.turn_on(now), Some("save-on"));
        // Yanıt gelene kadar yinelenir.
        assert_eq!(hold.tick(now + REPLY / 2), None);
        assert_eq!(hold.tick(now + REPLY * 2), Some("save-on"));
        assert!(hold.line(ON, now).ours && hold.is_done());
        assert!(!broken.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn the_users_own_save_off_is_kept() {
        let (mut hold, copy, now) = held("Saving is already turned off");
        drop(copy);
        hold.released().await;
        assert_eq!(hold.turn_on(now), None);
        assert!(hold.is_done());

        let (mut hold, _copy, now) = held(OFF);
        hold.typed("save-off");
        assert_eq!(hold.turn_on(now), None);
    }

    #[test]
    fn a_world_that_moved_spoils_the_copy() {
        for text in [
            ON,
            "[Ali: Automatic saving is now enabled]",
            "Saved the game",
            "Stopping the server",
        ] {
            let (mut hold, copy, now) = held(OFF);
            assert!(!hold.line("Ali joined the game", now).ours);
            assert!(!copy.broken().load(Ordering::SeqCst));
            assert!(!hold.line(text, now).ours, "{text}");
            assert!(copy.broken().load(Ordering::SeqCst), "{text}");
        }
    }

    #[test]
    fn silence_and_failure_still_turn_saving_on() {
        let (mut hold, mut receive, now) = begin();
        assert_eq!(hold.tick(now + REPLY * 2), Some("save-on"));
        assert!(receive.try_recv().unwrap().is_err());

        let (mut hold, mut receive, now) = begin();
        hold.line(OFF, now);
        assert_eq!(hold.tick(now + REPLY * 2), None);
        let failed = hold.line("Unable to save the game (is there enough disk space?)", now);
        assert_eq!(
            failed,
            Next {
                ours: false,
                command: Some("save-on")
            }
        );
        assert!(receive.try_recv().unwrap().is_err());
    }

    #[test]
    fn stopping_turns_saving_on_first() {
        let (hold, copy, _) = held(OFF);
        assert_eq!(hold.stop(), Some("save-on"));
        assert!(copy.broken().load(Ordering::SeqCst));

        let (hold, mut receive, _) = begin();
        drop(hold); // süreç öldü
        assert!(receive.try_recv().unwrap().is_err());
    }
}

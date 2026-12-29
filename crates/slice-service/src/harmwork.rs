//! Zarar istekleri: kaydedicinin durumu, liste, geri alma ve resimler.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use slice_proto::{Event as News, Harm, HarmState, Recorder, Reply, ServerId, Software, State};
use tokio::sync::oneshot;

use crate::{
    Result,
    files::now_ms,
    harm::{self, Event},
    process::Input,
    service::{Instance, Service},
    work::{Job, Kind, end_job},
};

/// CoreProtect'in Modrinth kimliği.
pub const RECORDER: &str = "Lu3KuzdV";
const FOLDER: &str = "plugins/CoreProtect";
/// CoreProtect bu kadar süre ses çıkarmazsa vazgeçilir.
const SILENCE: Duration = Duration::from_secs(120);
/// Geri alma bittikten sonra kayıtların yazılması için.
const SETTLE: Duration = Duration::from_secs(20);

type Frames = Arc<Vec<Vec<u8>>>;

/// Bir sunucunun son okunan zararları.
#[derive(Default)]
pub struct Harms {
    events: Mutex<Vec<Event>>,
    /// Aynı anda tek okuma; kayıtlar büyük olabilir.
    reading: tokio::sync::Mutex<()>,
    /// Son bakılan olayların kareleri. Kareler büyük, o yüzden birkaç tane.
    frames: tokio::sync::Mutex<Vec<(String, Frames)>>,
    /// Resimler için dünyanın en son ne zaman diske yazdırıldığı.
    saved: tokio::sync::Mutex<Option<Instant>>,
}

/// Bu kadar yeni kayıt, yeniden yazdırmadan kullanılır.
const FRESH: Duration = Duration::from_secs(10);
/// Bölge dosyaları bu kadar süre değişmezse yazma bitmiş sayılır.
const CALM: Duration = Duration::from_millis(1200);

impl Harms {
    fn events(&self) -> MutexGuard<'_, Vec<Event>> {
        self.events.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn find(&self, id: &str) -> Option<Event> {
        self.events().iter().find(|e| e.harm.id == id).cloned()
    }
}

/// `config.yml` içindeki `database-type`.
fn database_type(folder: &Path) -> Option<String> {
    let text = fs::read_to_string(folder.join("config.yml")).ok()?;
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("database-type:"))?;
    let value = line.split('#').next()?.trim().trim_matches(['"', '\'']);
    Some(value.to_ascii_lowercase())
}

/// Kurulurken, ilk açılıştan önce: kayıtlar dışarıdan okunabilen SQLite'ta tutulsun.
/// Daha önce çalışmış CoreProtect'in ayarına dokunmaz; eski kayıtları kaybolurdu.
pub fn prefer_sqlite(server: &Path) -> Result<()> {
    let folder = server.join(FOLDER);
    let used = fs::read_dir(&folder).is_ok_and(|entries| {
        let mut names = entries.flatten().map(|e| e.file_name());
        names.any(|name| {
            let name = name.to_string_lossy().into_owned();
            name == "config.yml" || name.starts_with("database")
        })
    });
    if used {
        return Ok(());
    }
    fs::create_dir_all(&folder).map_err(|e| format!("CoreProtect ayarı yazılamadı: {e}"))?;
    crate::files::write_atomic(&folder.join("config.yml"), b"database-type: sqlite\n")
}

/// Kayıt dosyası ya da neden okunamadığı.
fn recorder(server: &Path, on: bool) -> Result<PathBuf, Recorder> {
    let folder = server.join(FOLDER);
    let broken = |reason: String| Err(Recorder::Broken { reason });
    if !on {
        return broken("CoreProtect kapalı. Eklentiler ekranından açın.".into());
    }
    let kind = database_type(&folder);
    let file = folder.join("database.db");
    match kind.as_deref() {
        Some("sqlite") if file.is_file() => Ok(file),
        // Ayar dosyası yoksa CoreProtect daha hiç çalışmamıştır.
        None | Some("sqlite") => Err(Recorder::Waits),
        Some("duckdb") => broken(
            "CoreProtect kayıtlarını DuckDB'de tutuyor ve sunucu açıkken okunamıyor. Eski \
             kayıtları taşımak için konsola \"co migrate-db sqlite\" yazın."
                .into(),
        ),
        Some(kind) => broken(format!(
            "CoreProtect kayıtlarını {kind} ile tutuyor; yalnızca SQLite okunabiliyor."
        )),
    }
}

// ---- Konsol ----

/// Yazılmış bir `co rollback` ya da `co restore`'un sonucunu bekler.
pub struct Wait {
    reply: oneshot::Sender<Result<()>>,
    heard: Instant,
}

impl Wait {
    pub fn new(reply: oneshot::Sender<Result<()>>, now: Instant) -> Self {
        Self { reply, heard: now }
    }

    /// Bittiyse yanıtı yollar ve `None` olur.
    pub fn line(mut self, text: &str, now: Instant) -> Option<Self> {
        let (ours, said) = match text.strip_prefix("CoreProtect - ") {
            Some(said) => (true, said),
            None => (false, text),
        };
        let done = ["Rollback completed for ", "Restore completed for "];
        if done.iter().any(|start| said.starts_with(start)) {
            let _ = self.reply.send(Ok(()));
            return None;
        }
        // CoreProtect'in dil dosyasındaki ilerleme ve özet satırları.
        let progress = [
            "Rollback started",
            "Restore started",
            "Found ",
            "Modif",
            "Processed ",
            "Skipped ",
            "Time ",
            "Radius",
            "Restricted to ",
            "Included ",
            "Excluded ",
            "-----",
        ];
        let progress = progress.iter().any(|start| said.starts_with(start));
        if ours && (progress || said.contains("wait")) {
            self.heard = now;
            return Some(self);
        }
        let reason = if said.starts_with("User ") && said.ends_with(" not found.") {
            format!("CoreProtect kayıttaki bir adı tanımadı: {said}")
        } else if said.contains("rollback/restore is already in progress") {
            "CoreProtect başka bir geri alma yapıyor. Bitince yeniden deneyin.".into()
        } else if said.starts_with("Database busy") {
            "CoreProtect şu an meşgul. Biraz sonra yeniden deneyin.".into()
        } else if text.starts_with("Unknown or incomplete command") {
            "Sunucu CoreProtect komutunu tanımıyor. Eklenti yüklenmemiş olabilir.".into()
        } else if ours {
            format!("CoreProtect geri almadı: {said}")
        } else {
            return Some(self);
        };
        let _ = self.reply.send(Err(reason));
        None
    }

    pub fn tick(self, now: Instant) -> Option<Self> {
        if now.duration_since(self.heard) < SILENCE {
            return Some(self);
        }
        let text = "CoreProtect yanıt vermedi. Geri almanın sonucu belli değil, listeye bakın.";
        let _ = self.reply.send(Err(text.into()));
        None
    }
}

// ---- İstekler ----

impl Service {
    async fn read_harms(&self, instance: &Arc<Instance>) -> Result<(Recorder, Vec<Harm>)> {
        if instance.lock().record.software != Software::Paper {
            return Ok((Recorder::Unsupported, Vec::new()));
        }
        let list = self.scan(instance).await?;
        let plugin = list.iter().map(|found| &found.plugin).find(|p| {
            p.project.as_deref() == Some(RECORDER) || p.name.eq_ignore_ascii_case("CoreProtect")
        });
        let Some(on) = plugin.map(|p| p.on) else {
            instance.harms.events().clear();
            return Ok((Recorder::Missing, Vec::new()));
        };
        let _one = instance.harms.reading.lock().await;
        let server = instance.clone();
        let read = move || {
            let file = recorder(server.folder(), on)?;
            let now = (now_ms() / 1000) as i64;
            harm::read(&file, now).map_err(|reason| Recorder::Broken { reason })
        };
        let read = tokio::task::spawn_blocking(read)
            .await
            .map_err(|_| "Zarar kayıtları okunamadı.")?;
        Ok(match read {
            Ok(events) => {
                let harms = events.iter().map(|e| e.harm.clone()).collect();
                *instance.harms.events() = events;
                (Recorder::Ready, harms)
            }
            Err(recorder) => (recorder, Vec::new()),
        })
    }

    pub(crate) async fn harms(&self, server: &ServerId) -> Result<Reply> {
        let instance = self.instance(server)?;
        let (recorder, harms) = self.read_harms(&instance).await?;
        if let Some(busy) = &instance.lock().busy {
            instance.tell(busy.event(server));
        }
        Ok(Reply::Harms { recorder, harms })
    }

    pub(crate) fn change_harm(
        &self,
        server: &ServerId,
        harm: String,
        undo: bool,
        items_only: bool,
    ) -> Result<Reply> {
        self.not_closing()?;
        let instance = self.instance(server)?;
        let mut data = instance.lock();
        if !matches!(data.state, State::Running { .. }) {
            return Err("Bunun için sunucu açık olmalı.".into());
        }
        let job = Job::begin(&instance, &mut data, "Kayıt okunuyor", Kind::Harm)?;
        let (service, job) = (self.clone(), Arc::new(job));
        tokio::spawn(async move {
            let result = service.try_change_harm(&job, &harm, undo, items_only).await;
            let instance = job.instance.clone();
            instance.harms.frames.lock().await.clear();
            // Liste "bitti" haberinden önce gider; hata olsa da son hâli görünsün.
            if let Ok((recorder, harms)) = service.read_harms(&instance).await {
                instance.send(News::Harms {
                    server: instance.id.clone(),
                    recorder,
                    harms,
                });
            }
            end_job(job, &mut instance.lock(), result.err());
        });
        Ok(Reply::Done)
    }

    async fn try_change_harm(
        &self,
        job: &Arc<Job>,
        id: &str,
        undo: bool,
        items_only: bool,
    ) -> Result<()> {
        let instance = &job.instance;
        // Arayüzdeki liste eskimiş olabilir.
        if let (Recorder::Broken { reason }, _) = self.read_harms(instance).await? {
            return Err(reason);
        }
        let event = instance
            .harms
            .find(id)
            .ok_or("Bu zarar artık kayıtlarda yok.")?;
        let state = event.harm.state;
        let taken = event.harm.culprits.iter().any(|c| !c.taken.is_empty());
        let items = match (undo, state) {
            (true, HarmState::Undone) => return Err("Bu zarar zaten geri alınmış.".into()),
            (true, HarmState::ItemsBack) if items_only => {
                return Err("Eşyalar zaten geri konmuş.".into());
            }
            // Eşyası geri gelmiş ama blokları duran olay da buraya düşer.
            (true, _) if items_only && !taken => return Err("Bu olayda eşya alınmamış.".into()),
            (true, _) => items_only,
            (false, HarmState::Open) => return Err("Bu zarar geri alınmamış.".into()),
            (false, state) => state == HarmState::ItemsBack,
        };
        job.report(
            if undo {
                "Geri alınıyor"
            } else {
                "Geri alma bozuluyor"
            },
            0.2,
        );
        let command = event.command(undo, items, (now_ms() / 1000) as i64)?;
        let (reply, answer) = oneshot::channel();
        let input = instance.lock().input.clone().ok_or("Sunucu kapalı.")?;
        let sent = input.try_send(Input::Undo { command, reply });
        sent.map_err(|_| "Sunucu komutları okumuyor.")?;
        answer
            .await
            .map_err(|_| "Sunucu kapandı. Geri almanın sonucu belli değil, listeye bakın.")??;

        // Kayıtlar birkaç saniye gecikmeyle yazılır.
        job.report("Sonuç denetleniyor", 0.8);
        let end = Instant::now() + SETTLE;
        loop {
            self.read_harms(instance).await?;
            let now = instance.harms.find(id).map(|e| e.harm.state);
            let reached = match (undo, items) {
                (true, false) => now == Some(HarmState::Undone),
                (true, true) => now.is_some_and(|s| s != HarmState::Open),
                (false, _) => now == Some(HarmState::Open),
            };
            if reached {
                return Ok(());
            }
            if Instant::now() >= end {
                return Err("CoreProtect bitirdi ama zararın tamamı değişmedi.".into());
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    // ---- Resim ----

    /// `step`: "0".."steps" ya da "now". Olay yoksa ya da çizilemiyorsa `None`.
    pub async fn harm_picture(&self, server: &ServerId, id: &str, step: &str) -> Option<Vec<u8>> {
        let instance = self.instance(server).ok()?;
        let event = instance.harms.find(id)?;
        let maps = self.maps();
        let folder = instance.folder().to_owned();
        let (world, view) = (event.harm.world, event.harm.view);
        let server = server.clone();
        if step == "now" {
            self.save_world(&instance, true).await;
            let draw = move || maps.scenes(&server, &folder, world, view, &[Vec::new()]);
            return tokio::task::spawn_blocking(draw).await.ok()??.pop();
        }
        let step: u8 = step.parse().ok().filter(|step| *step <= event.harm.steps)?;
        // Oynatma bütün kareleri ister; hepsi birlikte çizilir, öteki istekler bekler.
        let mut frames = instance.harms.frames.lock().await;
        if let Some((_, frames)) = frames.iter().find(|(known, _)| known == id) {
            return frames.get(usize::from(step)).cloned();
        }
        // Değişmeyen bloklar diskten gelir; onlar da güncel olsun.
        self.save_world(&instance, false).await;
        let steps: Vec<_> = (0..=event.harm.steps)
            .map(|step| event.at_step(step))
            .collect();
        let draw = move || maps.scenes(&server, &folder, world, view, &steps);
        let drawn: Frames = Arc::new(tokio::task::spawn_blocking(draw).await.ok()??);
        if frames.len() >= 2 {
            frames.remove(0);
        }
        frames.push((id.to_owned(), drawn.clone()));
        drawn.get(usize::from(step)).cloned()
    }

    /// Açık sunucunun dünyasını diske yazdırır. Olmazsa diskteki hâliyle yetinilir.
    ///
    /// Oyun "Saved the game" dediğinde dosyalar henüz yazılmamış olabilir. `flush` bunu
    /// beklerdi ama oyunu da durdururdu; onun yerine dosyaların durulması beklenir.
    pub(crate) async fn save_world(&self, instance: &Arc<Instance>, again: bool) {
        // Aynı anda gelen resim istekleri tek kaydı paylaşır.
        let asked = Instant::now();
        let mut last = instance.harms.saved.lock().await;
        let enough = |at: Instant| at >= asked || !again && at.elapsed() < FRESH;
        if last.is_some_and(enough) {
            return;
        }
        let input = {
            let data = instance.lock();
            let open = matches!(data.state, State::Running { .. });
            data.input.clone().filter(|_| open)
        };
        let (reply, saved) = oneshot::channel();
        if let Some(input) = input
            && input
                .try_send(Input::Save {
                    reply,
                    fresh: again,
                })
                .is_ok()
        {
            let _ = tokio::time::timeout(Duration::from_secs(15), saved).await;
            let world = instance.folder().join("world");
            let calm = tokio::task::spawn_blocking(move || {
                let (start, mut seen, mut since) = (Instant::now(), None, Instant::now());
                while since.elapsed() < CALM && start.elapsed() < Duration::from_secs(8) {
                    std::thread::sleep(Duration::from_millis(100));
                    let now = slice_mcmap::last_write(&world);
                    if now != seen {
                        (seen, since) = (now, Instant::now());
                    }
                }
            });
            let _ = calm.await;
        }
        *last = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_not_a_refusal() {
        // Gerçek Paper 26.3 ve CoreProtect 25.0 çıktısı.
        let (reply, mut answer) = oneshot::channel();
        let now = Instant::now();
        let mut wait = Some(Wait::new(reply, now));
        for line in [
            "CoreProtect - Rollback started on \"yaman\".",
            "CoreProtect - Found 2 chunks to modify.",
            "CoreProtect - Modified 1/2 chunks.",
            "CoreProtect - Modified 2/2 chunks.",
            "-----",
        ] {
            wait = wait.and_then(|w| w.line(line, now));
            assert!(answer.try_recv().is_err(), "{line}");
        }
        let end = "CoreProtect - Rollback completed for \"yaman\".";
        assert!(wait.and_then(|w| w.line(end, now)).is_none());
        assert_eq!(answer.try_recv(), Ok(Ok(())));
    }

    #[test]
    fn a_missing_name_is_a_refusal() {
        let (reply, mut answer) = oneshot::channel();
        let now = Instant::now();
        let line = "CoreProtect - User \"#tnt\" not found.";
        assert!(Wait::new(reply, now).line(line, now).is_none());
        assert!(answer.try_recv().unwrap().is_err());
    }

    use crate::files;

    #[test]
    fn the_recorder_says_why_it_cannot_be_read() {
        let name = format!("slice-kayitci-{}", files::random_hex(8).unwrap());
        let dir = files::Temporary(std::env::temp_dir().join(name));
        let folder = dir.0.join(FOLDER);
        prefer_sqlite(&dir.0).unwrap();
        assert_eq!(database_type(&folder).as_deref(), Some("sqlite"));
        assert_eq!(recorder(&dir.0, true), Err(Recorder::Waits));
        fs::write(folder.join("database.db"), "").unwrap();
        assert!(recorder(&dir.0, true).is_ok());
        let reason = |result| match result {
            Err(Recorder::Broken { reason }) => reason,
            other => panic!("{other:?}"),
        };
        assert!(reason(recorder(&dir.0, false)).contains("kapalı"));

        // DuckDB ile çalışmış kurulumun ayarı değişmez.
        fs::remove_file(folder.join("database.db")).unwrap();
        fs::write(folder.join("database.duckdb"), "").unwrap();
        fs::write(
            folder.join("config.yml"),
            "# a\ndatabase-type: \"duckdb\" # b\n",
        )
        .unwrap();
        prefer_sqlite(&dir.0).unwrap();
        assert!(reason(recorder(&dir.0, true)).contains("DuckDB"));
        fs::write(folder.join("config.yml"), "database-type: mysql\n").unwrap();
        assert!(reason(recorder(&dir.0, true)).contains("mysql"));
    }

    #[test]
    fn answers_are_understood() {
        let now = Instant::now();
        let hear = |lines: &[&str]| {
            let (send, mut receive) = oneshot::channel();
            let mut wait = Some(Wait::new(send, now));
            for line in lines {
                wait = wait.and_then(|w| w.line(line, now));
            }
            receive.try_recv().ok()
        };
        for prefix in ["", "CoreProtect - "] {
            let done = format!("{prefix}Rollback completed for \"yaman\".");
            assert_eq!(
                hear(&[
                    "CoreProtect - Rollback started on \"yaman\".",
                    "-----",
                    &done
                ]),
                Some(Ok(()))
            );
            let unknown = format!("{prefix}User \"#tnt\" not found.");
            assert!(hear(&[&unknown]).unwrap().unwrap_err().contains("#tnt"));
        }
        let other = hear(&["CoreProtect - The maximum rollback radius is 5."]);
        assert!(other.unwrap().unwrap_err().contains("maximum"));
        assert_eq!(hear(&["Ali joined the game", "User guide"]), None);
        let (send, mut receive) = oneshot::channel();
        assert!(Wait::new(send, now).tick(now + SILENCE).is_none());
        assert!(receive.try_recv().unwrap().is_err());
    }
}

//! Rust'ta sıfırlama (wipe): yeni harita, boş envanter. Öğrenilen planlar istenirse silinir.
//!
//! Oyun, haritası silinince ötekileri kendisi temizlemiyor (gerçek sunucuda denendi): ölümler,
//! oyuncu durumları ve tabela resimleri eski haritadan kalırdı. Klanlar, oyuncu adları, Rust+
//! eşleşmeleri ve yasaklar durur.

use std::{fs, path::Path, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use slice_proto::{BackupReason, Game, Reply, ServerId, State};

use crate::{
    Result, facepunch, files,
    process::Running,
    rustdeath,
    rustmaps::data_folder,
    rustmapsource::{self, Source},
    service::{Instance, Service},
    wipeplan::next_here,
    work::{Job, Kind, end_job, not_busy},
};

/// Silmeye başlamadan önce yazılır, bitince silinir: yarıda kesilen sıfırlama açılışta tamamlanır.
const INTENT: &str = "slice-sifirlama.json";
/// Haritayla birlikte anlamını yitirenler. Günlük dosyaları (`-wal`) da bu adlarla başlar.
const WORLD: [&str; 5] = [
    "proceduralmap.",
    "player.states.",
    "player.deaths.",
    "sv.files.",
    "relationship.",
];
const BLUEPRINTS: &str = "player.blueprints.";

/// Yapılacak sıfırlama; tohum ve boy seçilmiştir.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Intent {
    pub blueprints: bool,
    pub seed: String,
    pub world_size: u32,
    /// Takvimden geldi.
    #[serde(default)]
    pub planned: bool,
    /// Yeni dünyanın hazır haritası; yoksa oyun üretir.
    #[serde(default)]
    pub map: Option<Source>,
}

fn doomed(name: &str, blueprints: bool) -> bool {
    WORLD.iter().any(|start| name.starts_with(start))
        || blueprints && name.starts_with(BLUEPRINTS)
        // Hazır haritanınkiler `proceduralmap` ile başlamaz.
        || [".sav", ".map", ".navmesh"].iter().any(|end| name.ends_with(end))
        || [".sav.", "_occlusion_", "_oceanpatrol_"].iter().any(|part| name.contains(part))
}

fn erase(folder: &Path, blueprints: bool) -> Result<()> {
    // Ölüm yerleri eski haritaya ait.
    let _ = fs::remove_file(folder.join(rustdeath::FILE));
    let data = data_folder(folder);
    let entries = match fs::read_dir(&data) {
        Ok(entries) => entries,
        // Dünyası hiç kurulmamış.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{} okunamadı: {e}", data.display())),
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let file = entry.file_type().is_ok_and(|kind| kind.is_file());
        if file && doomed(&name.to_string_lossy(), blueprints) {
            fs::remove_file(entry.path())
                .map_err(|e| format!("{} silinemedi: {e}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// Yazılmış niyeti uygular; yoksa bir şey yapmaz. Sunucu kapalıyken çağrılır.
pub fn finish(instance: &Instance) -> Result<()> {
    let path = instance.folder().join(INTENT);
    let Ok(text) = fs::read(&path) else {
        return Ok(());
    };
    let intent: Intent =
        serde_json::from_slice(&text).map_err(|_| format!("{INTENT} okunamıyor."))?;
    erase(instance.folder(), intent.blueprints)?;
    rustmapsource::tidy(instance.folder(), intent.map.as_ref());
    {
        let mut data = instance.lock();
        data.record.seed = Some(intent.seed);
        data.record.world_size = Some(intent.world_size);
        data.record.map = intent.map;
        if intent.planned {
            data.record.wipes += 1;
            let plan = data.record.wipe_plan.as_ref();
            // Saat geri alınırsa aynı tarihe ikinci kez kurulmasın.
            let done = files::now_ms().max(data.record.wipe_at.unwrap_or_default());
            data.record.wipe_at = plan.and_then(|plan| next_here(plan, done));
            (data.told, data.wipe_tried, data.looked) = (None, None, None);
        }
        instance.save(&data.record)?;
    }
    fs::remove_file(&path).map_err(|e| format!("{INTENT} silinemedi: {e}"))
}

impl Service {
    /// `seed`: `None` aynı harita, boş yazı rastgele.
    pub(crate) fn wipe(
        &self,
        server: &ServerId,
        blueprints: bool,
        seed: Option<&str>,
        world_size: Option<u32>,
    ) -> Result<Reply> {
        self.not_closing()?;
        let instance = self.instance(server)?;
        if instance.game != Game::Rust {
            return Err("Sıfırlama yalnızca Rust sunucularında var.".into());
        }
        let record = instance.lock().record.clone();
        // Hazır harita, yeni bir tohum ya da boy istenmedikçe kalır.
        let map = record
            .map
            .clone()
            .filter(|_| seed.is_none() && world_size.is_none());
        let seed = match seed.map(str::trim) {
            None => record.seed.clone(),
            Some("") => None,
            Some(seed) => Some(seed.to_owned()),
        };
        let (seed, world_size) =
            facepunch::land(seed.as_deref(), world_size.or(record.world_size))?;
        let intent = Intent {
            blueprints,
            seed: seed.to_string(),
            world_size,
            planned: false,
            map,
        };
        self.begin_wipe(&instance, intent)?;
        Ok(Reply::Done)
    }

    pub(crate) fn begin_wipe(&self, instance: &Arc<Instance>, intent: Intent) -> Result<()> {
        let mut data = instance.lock();
        not_busy(&data)?;
        match data.state {
            State::Starting { .. } => return Err("Sunucu açılıyor. Açılınca deneyin.".into()),
            State::Stopping => return Err("Sunucu kapanıyor. Kapanınca deneyin.".into()),
            State::Installing { .. } => return Err("Kurulum sürüyor.".into()),
            _ if data.orphan.is_some_and(Running::alive) => {
                return Err("Sunucu arkada denetimsiz açık. Önce yeniden başlatın.".into());
            }
            _ => {}
        }
        let job = Job::begin(instance, &mut data, "Hazırlanıyor", Kind::Wipe)?;
        drop(data);
        let (service, job) = (self.clone(), Arc::new(job));
        tokio::spawn(async move {
            let result = service.carry_out_wipe(&job, &intent).await;
            let instance = job.instance.clone();
            let reopen = {
                let mut data = instance.lock();
                // Yeni tohum ve boy, "bitti" haberinden önce gitsin.
                let state = data.state.clone();
                instance.set(&mut data, state);
                let error = result.as_ref().err();
                end_job(job, &mut data, error.map(|e| format!("Sıfırlanmadı: {e}")));
                // Kapattıktan sonra olan hatada da sunucu kapalı kalmasın.
                std::mem::take(&mut data.reopen)
            };
            if reopen && let Err(e) = service.start(&instance) {
                instance.say(
                    slice_proto::LineKind::Error,
                    format!("Yeniden başlatılamadı: {e}"),
                );
            }
        });
        Ok(())
    }

    async fn carry_out_wipe(&self, job: &Arc<Job>, intent: &Intent) -> Result<()> {
        let instance = &job.instance;
        job.span(0.0, 0.8);
        if data_folder(instance.folder()).is_dir() {
            self.make_backup(job, BackupReason::BeforeWipe).await?;
        }
        job.check()?;
        // Bundan sonra iptal yok.
        job.span(0.0, 1.0);
        let open = |state: &State| matches!(state, State::Running { .. });
        if open(&instance.lock().state) {
            job.report("Oyunculara duyuruluyor", 0.82);
            self.announce(
                &instance.id,
                "Sunucu sıfırlanıyor. Birkaç dakika sonra yeni dünyayla açılacak.",
            )
            .await;
            tokio::time::sleep(self.config().wipe_notice).await;
            job.report("Sunucu kapatılıyor", 0.86);
            if open(&instance.lock().state) {
                self.stop(instance, false)?;
                instance.lock().reopen = true;
            }
            while instance.lock().input.is_some() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        job.report("Eski dünya siliniyor", 0.95);
        let text = serde_json::to_vec(intent).map_err(|e| e.to_string())?;
        files::write_atomic(&instance.folder().join(INTENT), &text)?;
        let target = instance.clone();
        tokio::task::spawn_blocking(move || finish(&target))
            .await
            .map_err(|_| "Silme beklenmedik şekilde durdu.")?
    }

    /// Sohbete yazar. Yanıt gelmemesi önemsizdir.
    pub(crate) async fn announce(&self, server: &ServerId, text: &str) {
        let _ = self.ask_rust(server, format!("say {text}")).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2638 sürümünün gerçek veri klasörü.
    #[test]
    fn only_the_world_goes() {
        let gone = [
            "player.deaths.20.db",
            "player.deaths.20.db-wal",
            "player.states.291.db",
            "proceduralmap.1000.12345.291.map",
            "proceduralmap.1000.12345.291.navmesh",
            "proceduralmap.1000.12345.291.sav",
            "proceduralmap.1000.12345.291.sav.1",
            "proceduralmap.1000.12345.291_occlusion_3.dat",
            "relationship.291.db",
            "sv.files.291.db",
            "koy_485806401.map",
            "koy.291.sav",
            "koy_485806401_occlusion_3.dat",
            "koy_485806401_oceanpatrol_1.dat",
        ];
        let kept = [
            "clans.291.db",
            "player.identities.20.db",
            "player.tokens.db",
            "sv.ugc_moderation.291.db",
            "Log.EAC.txt",
        ];
        for name in gone {
            assert!(doomed(name, false), "{name}");
        }
        for name in kept {
            assert!(!doomed(name, true), "{name}");
        }
        for name in ["player.blueprints.20.db", "player.blueprints.20.db-wal"] {
            assert!(!doomed(name, false) && doomed(name, true), "{name}");
        }
    }
}

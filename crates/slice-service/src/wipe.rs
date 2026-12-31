//! Rust'ta sıfırlama (wipe): yeni harita, boş envanter. Öğrenilen planlar istenirse silinir.
//!
//! Oyun, haritası silinince ötekileri kendisi temizlemiyor (gerçek sunucuda denendi): ölümler,
//! oyuncu durumları ve tabela resimleri eski haritadan kalırdı. Oyuncu adları, Rust+ eşleşmeleri ve
//! yasaklar hep durur; klanlar istenirse gider.

use std::{fs, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use slice_proto::{BackupReason, Game, Reply, ServerId, State};

use crate::{
    Result, facepunch, files,
    process::Running,
    rustdeath,
    rustmaps::data_folder,
    rustmapsource::{self, Source},
    service::{Instance, Service},
    wipefiles::{self, Goes},
    work::{Job, Kind, end_job, not_busy},
};

/// Silmeye başlamadan önce yazılır, bitince silinir: yarıda kesilen sıfırlama açılışta tamamlanır.
const INTENT: &str = "slice-sifirlama.json";

/// Yapılacak sıfırlama; harita seçilmiştir.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Intent {
    #[serde(flatten)]
    pub goes: Goes,
    pub seed: String,
    pub world_size: u32,
    /// Yeni dünyanın hazır haritası; yoksa oyun üretir.
    #[serde(default)]
    pub map: Option<Source>,
    /// Tarihi ilerleyecek planlar; elle yapılanda boş.
    #[serde(default)]
    pub plans: Vec<String>,
    /// Hangi anın sıfırlaması; plan elle çalıştırıldıysa `None`.
    #[serde(default)]
    pub due: Option<u64>,
}

/// Yazılmış niyeti uygular; yoksa bir şey yapmaz. Sunucu kapalıyken çağrılır.
pub fn finish(instance: &Instance) -> Result<()> {
    let path = instance.folder().join(INTENT);
    let Ok(text) = fs::read(&path) else {
        return Ok(());
    };
    let intent: Intent =
        serde_json::from_slice(&text).map_err(|_| format!("{INTENT} okunamıyor."))?;
    if intent.goes.world {
        // Ölüm yerleri eski haritaya ait.
        let _ = fs::remove_file(instance.folder().join(rustdeath::FILE));
    }
    wipefiles::erase(instance.folder(), &intent.goes)?;
    if intent.goes.world {
        rustmapsource::tidy(instance.folder(), intent.map.as_ref());
    }
    {
        let mut data = instance.lock();
        if intent.goes.world {
            data.record.seed = Some(intent.seed);
            data.record.world_size = Some(intent.world_size);
            data.record.map = intent.map;
        }
        let now = files::now_ms();
        for planned in &mut data.record.wipe_plans {
            if intent.plans.contains(&planned.plan.id) {
                planned.carried_out(now, intent.due);
            }
        }
        data.wiping = Default::default();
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
        let (seed, world_size) = match &map {
            // Hazır haritanın boyu üretilenlerin sınırlarına uymayabilir.
            Some(_) => (
                seed.unwrap_or_default(),
                record.world_size.unwrap_or(facepunch::USUAL_SIZE),
            ),
            None => {
                let size = world_size.or(record.world_size);
                let (seed, size) = facepunch::land(seed.as_deref(), size)?;
                (seed.to_string(), size)
            }
        };
        let intent = Intent {
            goes: Goes {
                world: true,
                blueprints,
                ..Goes::default()
            },
            seed,
            world_size,
            map,
            plans: Vec::new(),
            due: None,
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
        // Silinecek bir şey varsa önce yedek; alınamazsa buradan döner, hiçbir dosyaya dokunulmaz.
        let (target, goes) = (instance.clone(), intent.goes.clone());
        let look = move || wipefiles::find(target.folder(), &goes).map(|found| !found.is_empty());
        let any = tokio::task::spawn_blocking(look).await;
        let any = any.map_err(|_| "Silinecekler sayılamadı.")??;
        if any || data_folder(instance.folder()).is_dir() {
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
                if intent.goes.world {
                    "Sunucu sıfırlanıyor. Birkaç dakika sonra yeni dünyayla açılacak."
                } else {
                    "Sunucu kısa bir temizlik için kapanıyor. Birkaç dakika sonra açılacak."
                },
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
        job.report("Siliniyor", 0.95);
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

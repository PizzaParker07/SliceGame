//! Sunucu açılınca: dünyanın tohumu öğrenilir ve eski sürümümüzün izleri silinir.
//!
//! SliceGame 0.1 araziyi oyuna ürettiriyordu; chunk'ları `forceload` ile zorla yükler, bunları
//! `slice-uretim.json`'a yazardı. Yarıda kaldıysa onlar dünyada hâlâ yüklüdür ve sunucuyu yorar.
//! Artık üretim yapılmaz (bkz. docs/tohum.md), yalnızca o kayıt temizlenir.

use std::{collections::BTreeSet, fs, path::Path, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use slice_proto::World;
use tokio::sync::oneshot;

use crate::{
    Result, files,
    process::Input,
    rules::Expect,
    service::{Instance, Service},
};

const JOURNAL: &str = "slice-uretim.json";
const PATIENCE: Duration = Duration::from_secs(60);

type Chunk = (i32, i32);

/// Zorla yüklediğimiz dikdörtgen: iki ucu dahil, chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Cell {
    low: Chunk,
    high: Chunk,
}

impl Cell {
    fn chunks(self) -> impl Iterator<Item = Chunk> {
        let xs = self.low.0..=self.high.0;
        xs.flat_map(move |x| (self.low.1..=self.high.1).map(move |z| (x, z)))
    }

    /// `forceload` komutunun sonuna, blok olarak.
    fn blocks(self) -> String {
        let (low, high) = (self.low, self.high);
        format!(
            "{} {} {} {}",
            low.0 * 16,
            low.1 * 16,
            high.0 * 16 + 15,
            high.1 * 16 + 15
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Forced {
    world: World,
    cells: Vec<Cell>,
    /// Kullanıcının zaten zorla yükledikleri: bizimkiler kaldırılırken bunlara dokunulmaz.
    keep: BTreeSet<Chunk>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Journal {
    forced: Vec<Forced>,
}

fn game_name(world: World) -> &'static str {
    match world {
        World::Overworld => "minecraft:overworld",
        World::Nether => "minecraft:the_nether",
        World::End => "minecraft:the_end",
    }
}

fn command(world: World, rest: &str) -> String {
    format!("execute in {} run {rest}", game_name(world))
}

/// Kullanıcınınkileri atlayarak bizimkileri kaldıran komutlar.
fn removals(forced: &Forced) -> Vec<String> {
    let mut commands = Vec::new();
    let mut remove = |cell: Cell| {
        commands.push(command(
            forced.world,
            &format!("forceload remove {}", cell.blocks()),
        ));
    };
    for cell in &forced.cells {
        if !cell.chunks().any(|c| forced.keep.contains(&c)) {
            remove(*cell);
            continue;
        }
        // Aralarında kullanıcınınki var: sütun sütun, boşluklarla.
        for x in cell.low.0..=cell.high.0 {
            let mut start = None;
            for z in cell.low.1..=cell.high.1 + 1 {
                let ours = z <= cell.high.1 && !forced.keep.contains(&(x, z));
                match (ours, start) {
                    (true, None) => start = Some(z),
                    (false, Some(from)) => {
                        remove(Cell {
                            low: (x, from),
                            high: (x, z - 1),
                        });
                        start = None;
                    }
                    _ => {}
                }
            }
        }
    }
    commands
}

async fn ask(instance: &Instance, command: String, expect: Expect) -> Result<Option<String>> {
    let console = instance.lock().input.clone().ok_or("Sunucu kapalı.")?;
    let (reply, answer) = oneshot::channel();
    let input = Input::Rule {
        command,
        expect,
        shown: false,
        patience: PATIENCE,
        reply,
    };
    (console.try_send(input)).map_err(|_| "Sunucu komutları okumuyor.")?;
    answer.await.map_err(|_| "Sunucu kapandı.")?
}

impl Service {
    /// Sunucu hazır olunca.
    pub(crate) async fn settle_world(&self, instance: Arc<Instance>) {
        // Tohumu oyunun kendisi söyler; dosya düzeni sürüme göre değişir.
        if let Ok(Some(seed)) = ask(&instance, "seed".into(), Expect::Seed).await {
            instance.set_seed(Some(seed));
        } else {
            // 1.2.5'te bu komut yoktur.
            let world = crate::map::world_folder(instance.folder());
            if let Some(seed) = world.and_then(|world| crate::level::seed(&world)) {
                instance.set_seed(Some(seed.to_string()));
            }
        }
        if let Err(e) = release(&instance).await {
            eprintln!("{}: eski arazi kaydı temizlenemedi: {e}", instance.id.0);
        }
    }
}

/// Bizim zorla yüklediklerimizi bırakır. Oyunun onaylamadığı dünyanın kaydı durur (örneğin Nether
/// o sırada kapalıdır), sonraki açılışta yeniden denenir.
async fn release(instance: &Instance) -> Result<()> {
    let path = instance.folder().join(JOURNAL);
    let Ok(text) = fs::read(&path) else {
        return Ok(());
    };
    let journal: Journal = serde_json::from_slice(&text).unwrap_or_default();
    let mut left = Vec::new();
    for forced in journal.forced {
        let mut gone = true;
        for command in removals(&forced) {
            gone &= ask(instance, command, Expect::Forced).await?.is_some();
        }
        if !gone {
            left.push(forced);
        }
    }
    if left.is_empty() {
        return fs::remove_file(&path).map_err(|e| e.to_string());
    }
    let text = serde_json::to_vec(&Journal { forced: left }).map_err(|e| e.to_string())?;
    files::write_atomic(&path, &text)
}

/// Dünya henüz yok, birazdan kurulacak mı?
pub fn is_new(folder: &Path) -> bool {
    let world = crate::map::world_folder(folder);
    world.is_some_and(|world| !crate::level::file(&world).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_own_chunks_are_left_alone() {
        let cell = Cell {
            low: (0, 0),
            high: (1, 3),
        };
        let mut forced = Forced {
            world: World::Nether,
            cells: vec![cell],
            keep: BTreeSet::from([(9, 9)]),
        };
        let start = "execute in minecraft:the_nether run forceload remove";
        assert_eq!(removals(&forced), [format!("{start} 0 0 31 63")]);
        forced.keep.insert((1, 1));
        assert_eq!(
            removals(&forced),
            [
                format!("{start} 0 0 15 63"),
                format!("{start} 16 0 31 15"),
                format!("{start} 16 32 31 63")
            ]
        );
    }
}

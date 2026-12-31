//! Rust haritasındaki araçlar, helikopterler, dolaplar ve hayvanlar (`Ask::Things`).
//!
//! Tek kaynak `entity.find_entity`'dir ve her çağrısı bütün varlıkları tarar: 44 bin varlıkta
//! sunucuyu 13 – 41 ms durduruyor. O yüzden yalnızca biri bakarken, teker teker ve varlık sayısına
//! göre aralıklı sorulur. Yanıt süresi ölçü olamaz: RCON'un kendisi 100 ms bekletebiliyor. Adlar gerçek sunucuda üretilerek doğrulandı.

use std::time::{Duration, Instant};

use slice_proto::Thing;
use tokio::sync::oneshot;

use crate::rusttrack::{Entity, entities};

/// Yolunda bu geçen her şey. Araçların hepsi (kargo gemisi ve helikopterler dahil) ilkindedir.
const KINDS: [&str; 9] = [
    "entity.find_entity content/vehicles",
    "entity.find_entity \"npc/patrol helicopter\"",
    "entity.find_entity cupboard.tool",
    "entity.find_entity npc/ch47",
    "entity.find_entity bradleyapc",
    "entity.find_entity hotairballoon",
    "entity.find_entity travellingvendor",
    // Karadaki bütün hayvanlar, sonradan eklenen kedigiller ve timsah da.
    "entity.find_entity rust.ai/agents",
    "entity.find_entity simpleshark",
];
/// Aynı klasördeki süs canlıları: sayıları çok, haritada işe yaramazlar.
const SMALL: [&str; 9] = [
    "crabs",
    "crowflock",
    "frog",
    "jellyfish",
    "rabbit",
    "seagullflock",
    "seagullgroup",
    "seaturtle",
    "squirrel",
];
/// İlk turdan sonra: hareketliler sık, ötekiler seyrek.
const ROUND: [usize; 20] = [0, 1, 7, 2, 0, 1, 7, 3, 0, 1, 7, 4, 0, 1, 7, 5, 0, 8, 7, 6];
/// İki soru arasında en az bu kadar beklenir...
const REST: Duration = Duration::from_secs(2);
/// ...ve sorunun bedelinin bu katı: sorular sunucunun zamanının yüzde birini geçmesin.
const SHARE: u32 = 100;
/// Bin varlığı taramanın bedeli. Araç sorusunda uzun tablo da yazıldığı için üç katıdır.
const THOUSAND: Duration = Duration::from_micros(300);
/// Son istekten sonra bu kadar süre sorulmayı sürdürür.
const WANTED: Duration = Duration::from_secs(20);
const GIVE_UP: Duration = Duration::from_secs(10);

/// Başka bir şeye bağlıyken de araç sayılanlar (gemideki bot, feribottaki helikopter). Bağlı
/// ötekiler koltuk, depo gibi parçalardır.
const CARRIED: [&str; 19] = [
    "attackhelicopter.entity",
    "kayak",
    "minicopter.entity",
    "motorbike",
    "motorbike_sidecar",
    "pedalbike",
    "pedaltrike",
    "ptboat",
    "rhib",
    "ridablehorse",
    "rowboat",
    "scraptransporthelicopter",
    "snowmobile",
    "submarineduo.entity",
    "submarinesolo.entity",
    "2module_car_spawned.entity",
    "3module_car_spawned.entity",
    "4module_car_spawned.entity",
    "tugboat",
];

fn shown(kind: usize, entity: &Entity) -> bool {
    let name = entity.name.as_str();
    if entity.parent != 0 {
        return kind == 0 && CARRIED.contains(&name);
    }
    match kind {
        // Hurdalıktaki enkaz ve yere çakılı vagon araç değildir.
        0 => !name.starts_with("shreddable_") && !name.ends_with(".static"),
        1 => name == "patrolhelicopter",
        // Aynı klasörde petrol kulesinin alarmı da var.
        3 => name.starts_with("ch47"),
        6 => name == "travellingvendor",
        // Bilim insanları, tünel sakinleri ve leşler de bu klasördedir.
        7 => {
            let person = name.starts_with("scientist") || name.starts_with("npc_");
            !SMALL.contains(&name) && !person && !name.contains("corpse")
        }
        8 => name == "simpleshark",
        _ => true,
    }
}

type Waiter = oneshot::Sender<Vec<Thing>>;

#[derive(Default)]
pub struct Things {
    /// En son istendiği an.
    wanted: Option<Instant>,
    lists: [Vec<Thing>; KINDS.len()],
    /// Kaç soru yanıtlandı; ilk turda sırayla hepsi, sonra [`ROUND`].
    turn: usize,
    asked: Option<Instant>,
    next: Option<Instant>,
    waiters: Vec<Waiter>,
    /// Sunucunun son söylediği varlık sayısı.
    pub entities: u32,
}

impl Things {
    /// İlk tur bitmediyse yanıt o bitince gelir.
    pub fn want(&mut self, reply: Waiter, now: Instant) {
        let idle = self.wanted.is_none_or(|at| now.duration_since(at) > WANTED);
        if idle && self.asked.is_none() {
            // Eskisi bayattır.
            self.turn = 0;
            self.next = None;
        }
        self.wanted = Some(now);
        if self.turn >= KINDS.len() {
            let _ = reply.send(self.all());
        } else {
            self.waiters.push(reply);
        }
    }

    fn all(&self) -> Vec<Thing> {
        self.lists.iter().flatten().cloned().collect()
    }

    fn kind(&self) -> usize {
        match self.turn.checked_sub(KINDS.len()) {
            None => self.turn,
            Some(later) => ROUND[later % ROUND.len()],
        }
    }

    /// Şimdi yazılacak komut.
    pub fn question(&mut self, now: Instant) -> Option<&'static str> {
        let wanted = self
            .wanted
            .is_some_and(|at| now.duration_since(at) <= WANTED);
        let waits = self
            .asked
            .is_some_and(|at| now.duration_since(at) < GIVE_UP);
        if !wanted || waits || self.next.is_some_and(|next| now < next) {
            return None;
        }
        self.asked = Some(now);
        Some(KINDS[self.kind()])
    }

    pub fn answer(&mut self, text: &str, now: Instant) {
        if self.asked.take().is_none() {
            return;
        }
        let kind = self.kind();
        let found = entities(text).into_iter().filter(|e| shown(kind, e));
        self.lists[kind] = found.map(thing).collect();
        self.turn += 1;
        if self.turn < KINDS.len() {
            // İlk tur kısa: bakan beklemesin.
            self.next = None;
            return;
        }
        let cost = THOUSAND * self.entities.div_ceil(1000) * if kind == 0 { 3 } else { 1 };
        self.next = Some(now + REST.max(cost * SHARE));
        let all = self.all();
        for waiter in self.waiters.drain(..) {
            let _ = waiter.send(all.clone());
        }
    }

    /// Bağlantı koptu.
    pub fn cut(&mut self) {
        *self = Self {
            entities: self.entities,
            ..Self::default()
        };
    }
}

fn thing(entity: Entity) -> Thing {
    let [x, y, z] = entity.at;
    Thing {
        id: entity.id,
        kind: entity.name,
        x,
        y,
        // Oyunda z kuzeye, bizde güneye artar.
        z: -z,
        angle: entity.angle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u64, parent: u64, name: &str) -> String {
        format!(
            "sv    {id}  272655094 {parent}      {name}   (10.00, 20.00, -300.00) (0.00, 0.00, 0.00) \
             (0.00, 90.00, 0.00) (0.00, 0.00, 0.00)  \n"
        )
    }

    #[test]
    fn parts_and_wrecks_are_left_out() {
        let kept = |kind: usize, parent: u64, name: &str| {
            let found = entities(&row(5, parent, name));
            shown(kind, &found[0])
        };
        for name in [
            "minicopter.entity",
            "cargoshiptest",
            "ridablehorse",
            "yeni.arac",
        ] {
            assert!(kept(0, 0, name), "{name}");
        }
        for name in ["shreddable_pickuptruck", "traincaboose.static"] {
            assert!(!kept(0, 0, name), "{name}");
        }
        assert!(kept(0, 9, "rhib") && !kept(0, 9, "rowboat_storage"));
        assert!(kept(1, 0, "patrolhelicopter") && !kept(1, 9, "patrolhelicoptermarker"));
        assert!(kept(3, 0, "ch47scientists.entity") && !kept(3, 0, "alarmsytstem"));
        assert!(!kept(6, 0, "travellingvendormarker"));
        assert!(kept(2, 0, "cupboard.tool.retro.deployed"));
        for name in ["bear", "polarbear", "wolf2", "panther", "yeni.hayvan"] {
            assert!(kept(7, 0, name), "{name}");
        }
        for name in [
            "jellyfish",
            "seagullflock",
            "scientist2",
            "npc_tunneldweller",
            "chicken.corpse",
        ] {
            assert!(!kept(7, 0, name), "{name}");
        }
        assert!(kept(8, 0, "simpleshark"));
    }

    #[test]
    fn it_asks_only_while_watched_and_not_too_often() {
        let start = Instant::now();
        let mut things = Things {
            entities: 44_000,
            ..Things::default()
        };
        assert_eq!(things.question(start), None, "kimse bakmıyor");
        let (reply, mut answer) = oneshot::channel();
        things.want(reply, start);
        for kind in KINDS {
            assert_eq!(things.question(start), Some(kind));
            assert_eq!(things.question(start), None, "yanıt beklenirken sorulmaz");
            assert!(answer.try_recv().is_err());
            things.answer(&row(5, 0, "ch47.entity"), start);
        }
        let first = answer.try_recv().unwrap();
        let one = &first[0];
        assert_eq!((one.x, one.z, one.angle), (10.0, 300.0, 90.0));

        assert_eq!(things.question(start + REST / 2), None);
        let later = start + REST;
        assert_eq!(things.question(later), Some(KINDS[0]));
        things.answer("realm entity\n", later);
        // Araç sorusu yaklaşık 40 ms sürer: ardından 4 saniye.
        assert_eq!(things.question(later + Duration::from_millis(3900)), None);
        assert_eq!(
            things.question(later + Duration::from_secs(4)),
            Some(KINDS[1])
        );
        things.answer("realm entity\n", later);
        // Hazır liste hemen gelir; araçlar artık yok.
        let (reply, mut answer) = oneshot::channel();
        things.want(reply, later);
        assert_eq!(answer.try_recv().unwrap().len(), first.len() - 1);
        // Kimse bakmayınca durur, yeniden bakılınca baştan sorar.
        let long = later + WANTED * 2;
        assert_eq!(things.question(long), None);
        let (reply, mut answer) = oneshot::channel();
        things.want(reply, long);
        assert!(answer.try_recv().is_err());
        assert_eq!(things.question(long), Some(KINDS[0]));
        // Yanıtsız kalan soru yinelenir.
        assert_eq!(things.question(long + GIVE_UP), Some(KINDS[0]));
    }
}

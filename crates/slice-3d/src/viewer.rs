//! Arayüzün gördüğü yüz ve çizim döngüsü.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use glam::{DVec2, DVec3};
use image::RgbaImage;
use slice_proto::solid::{Piece, SIDE};

use crate::{
    camera::{Mover, Pose, Steer, View},
    detail::{Quality, Tuner},
    drape::{self, Sheet},
    guard::Guard,
    people::{Crowd, Person},
    render::{Pending, Renderer, Shot, in_sight},
    scene::{Distant, FAR_SIDE, Hit, Loaded, Place, Prepared, place_of},
    sky::{Sky, World},
};

/// Işınlar en çok bu kadar uzağa bakar, blok.
const SIGHT: f64 = 1200.0;
/// Bir karede parça yüklemeye ayrılan en az süre. Kare zaten yavaşsa yarısı kadarı.
const UPLOAD: Duration = Duration::from_millis(4);
/// Yalnızca su dalgalanırken saniyedeki kare.
const CALM_STEP: Duration = Duration::from_millis(33);
/// Aynı anda ekran kartında bekleyen kare.
const FLIGHT: usize = 2;

/// Görünümün mantıksal boyutu ve ekranın ölçeği (HiDPI).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
}

impl Size {
    fn pixels(self) -> (u32, u32) {
        let of = |n: f32| ((n * self.scale).round() as u32).clamp(1, 8192);
        (of(self.width), of(self.height))
    }

    fn aspect(self) -> f64 {
        f64::from(self.width.max(1.0)) / f64::from(self.height.max(1.0))
    }

    fn part(self, at: [f32; 2]) -> DVec2 {
        DVec2::new(
            f64::from(at[0]) / f64::from(self.width.max(1.0)),
            f64::from(at[1]) / f64::from(self.height.max(1.0)),
        )
    }
}

/// Bitmiş bir kare.
#[derive(Clone)]
pub struct Frame {
    /// Piksel sırası BGRA'dır (GPUI'nin `RenderImage` için beklediği biçim), opak.
    pub image: RgbaImage,
    /// İniş ya da kalkış geçişi sürüyor.
    pub gliding: bool,
    /// Her şey yerinde: kamera durdu, bekleyen parça kalmadı ve bu kareden sonra verilmiş
    /// komut yok.
    pub settled: bool,
    /// Kamera, dünya ya da görünen biri kıpırdıyor: sonraki kare hemen arkada. Suyun ve
    /// bulutların kendi hâlindeki kıpırtısı sayılmaz.
    pub moving: bool,
}

/// Bir dünya noktasının ekrandaki yeri.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub at: [f32; 2],
    /// Kameraya uzaklık, blok.
    pub distance: f32,
    /// Önünde blok var.
    pub hidden: bool,
}

/// Ayarlar ekranı ve hata bildirimi için.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// Ekran kartının adı.
    pub adapter: String,
    pub backend: String,
    /// Şu an kullanılan basamak; `Auto` olmaz.
    pub quality: Quality,
    /// Bir karenin çizilip belleğe gelmesi, milisaniye.
    pub frame_ms: f32,
    pub pieces: usize,
    pub quads: u32,
}

/// Alınmayı bekleyen kare ve çizildiği an.
struct Done {
    frame: Frame,
    view: View,
    /// O ana kadar işlenmiş komut.
    orders: u64,
    people: Vec<(u64, DVec3)>,
}

/// Serilmeyi bekleyen karo.
struct Raw {
    place: Place,
    image: RgbaImage,
    /// Hangi `clear`'dan sonra istendi; eski dünyanın karosu yenisine serilmez.
    epoch: u64,
}

type Notify = Box<dyn Fn() + Send>;

#[derive(Default)]
struct Shared {
    loaded: Loaded,
    latest: Option<Done>,
    trouble: Option<String>,
    stats: Stats,
    /// Verilen karolar; `true` tam boy (ya da orada karo yok, daha iyisi gelmez).
    drapes: HashMap<Place, bool>,
    epoch: u64,
    /// Parça istenecek merkez, bakış yönü ve yarıçap.
    focus: DVec3,
    ahead: DVec3,
    far_radius: i32,
    /// Son çizilen bakış ve duruş.
    live: Option<(View, Pose)>,
    radius: i32,
}

enum Order {
    Do(Box<dyn FnOnce(&mut Studio) + Send>),
    /// Oyuncular: görünmeyenlerin yürümesi kare istemez.
    People(Vec<Person>),
    /// Kare alındı: yalnızca uyandırır, yeni kare istemez.
    Taken,
}

/// 3B görünüm. Düşünce iş parçacığı da kapanır.
pub struct Viewer {
    orders: Option<Sender<Order>>,
    /// Verilen komut sayısı.
    sent: AtomicU64,
    shared: Arc<Mutex<Shared>>,
    /// Arayüzün elindeki kare hangi bakıştan çizildi, görünümün boyutu ve kesit.
    seen: Mutex<(Option<View>, Size, Option<f64>)>,
    /// Son alınan karedeki oyuncuların yeri.
    met: Mutex<Vec<(u64, DVec3)>>,
    /// Son verilen oyuncu listesi; aynısı yeniden verilince kare istenmez.
    told: Mutex<Vec<Person>>,
    thread: Option<JoinHandle<()>>,
    /// Karoları küçültüp hazırlayan iş parçacığı; ilk karoda açılır.
    press: OnceLock<Sender<Raw>>,
}

fn far_place(at: DVec3) -> Place {
    let side = f64::from(FAR_SIDE);
    ((at.x / side).floor() as i32, (at.z / side).floor() as i32)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Viewer {
    /// Hemen döner; ekran kartı arka planda açılır. Açılamazsa `trouble()` nedenini söyler.
    pub fn start(size: Size) -> Self {
        let shared = Arc::new(Mutex::new(Shared {
            radius: 8,
            ..Default::default()
        }));
        let (orders, inbox) = channel();
        let theirs = shared.clone();
        let thread = std::thread::Builder::new()
            .name("slice-3d".into())
            .spawn(move || run(&inbox, &theirs, size));
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(e) => {
                lock(&shared).trouble = Some(format!("3B görünüm başlatılamadı: {e}"));
                None
            }
        };
        Self {
            orders: Some(orders),
            sent: AtomicU64::new(0),
            shared,
            seen: Mutex::new((None, size, None)),
            met: Mutex::default(),
            told: Mutex::default(),
            thread,
            press: OnceLock::new(),
        }
    }

    fn order(&self, order: impl FnOnce(&mut Studio) + Send + 'static) {
        self.send(Order::Do(Box::new(order)));
    }

    fn send(&self, order: Order) {
        if let Some(orders) = &self.orders {
            self.sent.fetch_add(1, Ordering::SeqCst);
            // İş parçacığı durduysa neden `trouble()` içindedir.
            let _ = orders.send(order);
        }
    }

    /// Görünüm artık çalışmıyorsa kullanıcıya gösterilebilir nedeni.
    pub fn trouble(&self) -> Option<String> {
        lock(&self.shared).trouble.clone()
    }

    pub fn stats(&self) -> Stats {
        lock(&self.shared).stats.clone()
    }

    /// Yeni kare hazır olunca (ve sorun çıkınca) çizim iş parçacığından çağrılır.
    pub fn on_frame(&self, notify: impl Fn() + Send + 'static) {
        self.order(move |s| s.notify = Some(Box::new(notify)));
    }

    /// Son alınandan beri yeni kare varsa verir. Kare alınmadıkça yenisi çizilmez.
    pub fn frame(&self) -> Option<Frame> {
        let Done {
            mut frame,
            view,
            orders: done,
            people,
        } = lock(&self.shared).latest.take()?;
        *lock(&self.met) = people;
        // Kare yoldayken verilen komut (yeni parça, kamera) bu karede yoktur.
        frame.settled &= done == self.sent.load(Ordering::SeqCst);
        lock(&self.seen).0 = Some(view);
        if let Some(orders) = &self.orders {
            let _ = orders.send(Order::Taken);
        }
        Some(frame)
    }

    /// Alınmayı bekleyen kare ya da bildirilecek sorun var mı? Arayüz boşuna çizilmesin diye
    /// önce buna bakar.
    pub fn has_news(&self) -> bool {
        let shared = lock(&self.shared);
        shared.latest.is_some() || shared.trouble.is_some()
    }

    pub fn resize(&self, size: Size) {
        let mut seen = lock(&self.seen);
        if seen.1 != size {
            seen.1 = size;
            self.order(move |s| s.size = size);
        }
    }

    // --- Dünya ---

    /// 16 piksellik karelere dizilmiş RGBA atlas.
    pub fn set_atlas(&self, atlas: RgbaImage) {
        self.order(move |s| s.renderer.set_atlas(&atlas));
    }

    /// Parçayı koyar ya da yeniler. Dünyada olmayan yer için boş parça ver, bir daha istenmesin.
    pub fn put(&self, x: i32, z: i32, piece: Piece) {
        lock(&self.shared).loaded.near.entry((x, z)).or_insert(None);
        self.order(move |s| {
            // Ekranda eskisi duran parça yenilerin önüne geçer; bekleyen eski hâli de atılır.
            s.queue.retain(|(place, _)| *place != (x, z));
            if s.renderer.has((x, z)) {
                s.queue.push_front(((x, z), piece));
            } else {
                s.queue.push_back(((x, z), piece));
            }
        });
    }

    pub fn drop(&self, x: i32, z: i32) {
        lock(&self.shared).loaded.near.remove(&(x, z));
        self.order(move |s| s.forget((x, z)));
    }

    /// Bütün parçaları ve oyuncuları siler (başka dünyaya geçerken).
    pub fn clear(&self) {
        {
            let mut shared = lock(&self.shared);
            shared.loaded = Loaded::default();
            shared.drapes.clear();
            shared.epoch += 1;
        }
        lock(&self.told).clear();
        self.order(|s| {
            s.queue.clear();
            s.far_queue.clear();
            s.crowd.clear();
            s.renderer.clear();
        });
    }

    /// Parça yüklü mü (ya da ekran kartına geçmek üzere mi)? Görünümün bıraktığı parça değildir.
    pub fn has(&self, x: i32, z: i32) -> bool {
        lock(&self.shared).loaded.near.contains_key(&(x, z))
    }

    /// [`Viewer::has`]'ın uzak parçalar için olanı.
    pub fn has_far(&self, x: i32, z: i32) -> bool {
        lock(&self.shared).loaded.far.contains_key(&(x, z))
    }

    /// Kameraya göre eksik parçalar, yakından uzağa; görüş yönündekiler önce. Uzakta kalanları
    /// görünüm kendisi bırakır, dönünce yeniden istenir. İstenip gelmemiş olanı arayüz bilir.
    pub fn wanted(&self) -> Vec<Place> {
        let shared = lock(&self.shared);
        let around = place_of(shared.focus.x, shared.focus.z);
        missing(&shared, around, shared.radius, SIDE, |place| {
            shared.loaded.near.contains_key(&place)
        })
    }

    // --- Ufuk ---

    /// Kaba uzak parça (`slice-mcmap`'in `Map::far`'ı): 128×128 blok, `x` ve `z` blok / 128.
    /// Yakın parçası yüklü 32 blokluk kareler kendiliğinden gizlenir. Olmayan yer için boş parça
    /// ver. Hiç verilmezse görüş yakın parçaların yarıçapında kalır.
    pub fn put_far(&self, x: i32, z: i32, piece: Piece) {
        let mut shared = lock(&self.shared);
        shared.loaded.far.entry((x, z)).or_insert(None);
        drop(shared);
        self.order(move |s| s.far_queue.push_back(((x, z), piece)));
    }

    pub fn drop_far(&self, x: i32, z: i32) {
        lock(&self.shared).loaded.far.remove(&(x, z));
        self.order(move |s| {
            s.far_queue.retain(|(p, _)| *p != (x, z));
            s.renderer.drop_far((x, z));
        });
    }

    /// [`Viewer::wanted`]'in uzak parçalar için olanı.
    pub fn wanted_far(&self) -> Vec<Place> {
        let shared = lock(&self.shared);
        let around = far_place(shared.focus);
        missing(&shared, around, shared.far_radius, FAR_SIDE, |place| {
            shared.loaded.far.contains_key(&place)
        })
    }

    /// Ekranda görünen alanın (görüş yarıçapı içinde) yüklü oranı, 0..=1. İnişte 2B haritayı
    /// altta tutmak için; ucuzdur, her karede sorulabilir.
    pub fn loaded_near(&self) -> f32 {
        let shared = lock(&self.shared);
        let Some((view, pose)) = shared.live else {
            return 0.0;
        };
        let reach = f64::from(shared.radius * SIDE) * 0.9;
        let (mut seen, mut have) = (0, 0);
        for i in 0..96 {
            let at = DVec2::new(
                (f64::from(i % 12) + 0.5) / 12.0,
                (f64::from(i / 12) + 0.5) / 8.0,
            );
            let way = view.ray(at);
            let far = (pose.pivot.y - view.eye.y) / way.y;
            if way.y >= 0.0 || far <= 0.0 {
                continue;
            }
            let ground = view.eye + way * far;
            if (ground - shared.focus).length() > reach {
                continue;
            }
            seen += 1;
            let place = place_of(ground.x, ground.z);
            have += i32::from(matches!(shared.loaded.near.get(&place), Some(Some(_))));
        }
        if seen == 0 {
            // Yatay ya da yukarı bakış: bulunulan yer yeter.
            let place = place_of(shared.focus.x, shared.focus.z);
            return f32::from(matches!(shared.loaded.near.get(&place), Some(Some(_))));
        }
        have as f32 / seen as f32
    }

    // --- Oyuncular ---

    /// Bu dünyadaki oyuncular. Aradaki yürüyüşü [`Track`](crate::Track) tamamlar; ışınlanan
    /// gittiği yerde belirir, listeden çıkan söner. Aynı liste yeniden verilirse bir şey yapmaz,
    /// her karede çağrılabilir. Ekranda görünmeyenler kare çizdirmez.
    pub fn set_people(&self, people: Vec<Person>) {
        let mut told = lock(&self.told);
        if *told != people {
            told.clone_from(&people);
            self.send(Order::People(people));
        }
    }

    /// Oyuncunun son alınan karedeki yeri (ayakları); ad etiketi gövdeden kaymasın. `project`'e
    /// 2 blok üstü verilirse başının üstüne düşer.
    pub fn person_at(&self, id: u64) -> Option<[f64; 3]> {
        let met = lock(&self.met);
        met.iter().find(|m| m.0 == id).map(|m| m.1.into())
    }

    // --- Giydirme ---

    /// Uzak parçanın üstüne serilecek 2B karo: `put_far` ile aynı adres, karonun üstü kuzey.
    /// Yalnızca `spare`'i 3 olan yüzlere serilir; gelene kadar köşe rengi görünür. En iyisi
    /// 512×512'dir. Orada karo yoksa boş (0×0) resim ver. Beklemez; küçültme başka iş
    /// parçacığındadır.
    pub fn put_drape(&self, x: i32, z: i32, image: RgbaImage) {
        let place = (x, z);
        let epoch = {
            let mut shared = lock(&self.shared);
            shared.drapes.insert(place, true);
            shared.epoch
        };
        let press = self.press.get_or_init(|| {
            let (send, inbox) = channel::<Raw>();
            if let Some(orders) = self.orders.clone() {
                let shared = self.shared.clone();
                // Açılamazsa karolar serilmez, köşe renkleri kalır.
                let _ = std::thread::Builder::new()
                    .name("slice-3d-karo".into())
                    .spawn(move || press(&inbox, &orders, &shared));
            }
            send
        });
        self.sent.fetch_add(1, Ordering::SeqCst);
        let raw = Raw {
            place,
            image,
            epoch,
        };
        if press.send(raw).is_err() {
            self.sent.fetch_sub(1, Ordering::SeqCst);
        }
    }

    pub fn drop_drape(&self, x: i32, z: i32) {
        lock(&self.shared).drapes.remove(&(x, z));
        self.order(move |s| s.renderer.drapes().drop((x, z)));
    }

    /// Karosu eksik uzak parçalar, yakından uzağa. Yaklaşılan yerin karosu tam boy tutulmadıysa
    /// yeniden istenir. Giydirilecek yüzü olmayan dünyada (Minecraft) hep boştur.
    pub fn wanted_drapes(&self) -> Vec<Place> {
        let shared = lock(&self.shared);
        let around = far_place(shared.focus);
        let eye = shared.live.map(|(view, _)| view.eye);
        let radius = shared.far_radius.min(drape::REACH);
        missing(&shared, around, radius, FAR_SIDE, |place| {
            let far = shared.loaded.far.get(&place);
            let draped = matches!(far, Some(Some(heights)) if heights.draped);
            let enough = match shared.drapes.get(&place) {
                None => false,
                Some(sharp) => *sharp || !eye.is_some_and(|eye| drape::is_close(place, eye)),
            };
            !draped || enough
        })
    }

    // --- Hava ---

    pub fn set_world(&self, world: World) {
        self.order(move |s| s.world = world);
    }

    /// Gün saati: 0 gece yarısı, 0,25 gün doğumu, 0,5 öğle. Yeni saate yumuşakça geçilir.
    pub fn set_hour(&self, hour: f32) {
        self.order(move |s| s.hour_goal = hour.rem_euclid(1.0));
    }

    /// Su ve bulutlar kıpırdasın, saat yumuşakça geçsin mi. Kapalıyken duran görüntü hiç
    /// yeniden çizilmez.
    pub fn animate(&self, on: bool) {
        self.order(move |s| s.animate = on);
    }

    /// Bu yüksekliğin üstü çizilmez: Nether tavanının ya da mağaradaki oyuncunun üstünü açar.
    pub fn set_ceiling(&self, y: Option<f64>) {
        lock(&self.seen).2 = y;
        self.order(move |s| s.ceiling = y);
    }

    pub fn set_quality(&self, quality: Quality) {
        self.order(move |s| {
            s.tuner.ask(quality);
            s.retune();
        });
    }

    // --- Kamera ---

    /// Kamerayı geçişsiz yerleştirir.
    pub fn jump(&self, pose: Pose) {
        self.order(move |s| {
            s.guard.reset();
            s.mover.jump(pose);
        });
    }

    /// Son çizilen karedeki duruş; ilk kareden önce `None`.
    pub fn pose(&self) -> Option<Pose> {
        lock(&self.shared).live.map(|(_, pose)| pose)
    }

    /// Kamerayı verilen sürede yumuşakça götürür.
    pub fn glide(&self, pose: Pose, seconds: f32) {
        self.order(move |s| s.mover.glide(pose, f64::from(seconds)));
    }

    /// 2B haritadan iniş. `center`: haritanın ortası (y: zemin), `per_pixel`: bir mantıksal
    /// pikselin kaç blok olduğu. İlk kare haritayla örtüşür.
    pub fn land(&self, center: [f64; 3], per_pixel: f64) {
        self.order(move |s| {
            let height = f64::from(s.size.height);
            s.guard.reset();
            s.mover.land(center.into(), per_pixel, height);
        });
    }

    /// 2B haritaya dönüş; `Frame::gliding` düşünce haritaya geçilebilir.
    pub fn lift(&self, center: [f64; 3], per_pixel: f64) {
        self.order(move |s| {
            let height = f64::from(s.size.height);
            s.mover.lift(center.into(), per_pixel, height);
        });
    }

    /// Serbest uçuşa geçer.
    pub fn fly(&self) {
        self.order(|s| s.mover.fly());
    }

    /// Bakılan noktanın çevresinde dönmeye geçer.
    pub fn orbit(&self) {
        self.order(|s| {
            let ahead = s.reach();
            s.mover.orbit(ahead);
        });
    }

    /// Oyuncuyu izler; konum geldikçe yeniden çağır. `None` bırakır.
    pub fn follow(&self, point: Option<[f64; 3]>) {
        self.order(move |s| s.mover.follow(point.map(DVec3::from)));
    }

    /// Basılı yön tuşları; tuş bırakılınca sıfırla yeniden çağır.
    pub fn steer(&self, steer: Steer) {
        self.order(move |s| s.mover.steer(steer));
    }

    /// Fareyle bakma ya da döndürme, mantıksal piksel.
    pub fn look(&self, dx: f32, dy: f32) {
        self.order(move |s| s.mover.look(DVec2::new(dx.into(), dy.into())));
    }

    /// Zemini tutup sürükleme, mantıksal piksel.
    pub fn pan(&self, dx: f32, dy: f32) {
        self.order(move |s| {
            let (height, reach) = (f64::from(s.size.height), s.reach());
            let delta = DVec2::new(dx.into(), dy.into());
            s.mover.pan(delta, height, reach);
        });
    }

    /// Artı yaklaştırır (tekerleğin bir çentiği için ~0,15). `at`: imlecin yeri; oraya gidilir ve
    /// 4 blok kala durulur. Uzaklaşınca bakış haritaya doğru kalkar.
    pub fn zoom(&self, amount: f32, at: Option<[f32; 2]>) {
        let hit = at.and_then(|at| {
            let (eye, way) = self.ray(at)?;
            let hit = self.cast(eye, way, true)?;
            Some((eye + way * hit.distance, hit.distance))
        });
        self.order(move |s| {
            let reach = hit.map_or_else(|| s.reach(), |(_, away)| away);
            s.mover
                .zoom(f64::from(amount), hit.map(|(point, _)| point), reach);
        });
    }

    // --- Ekran ile dünya arası ---

    fn ray(&self, at: [f32; 2]) -> Option<(DVec3, DVec3)> {
        let (view, size, _) = *lock(&self.seen);
        let view = view?;
        Some((view.eye, view.ray(size.part(at))))
    }

    fn cast(&self, from: DVec3, way: DVec3, clear: bool) -> Option<Hit> {
        let ceiling = lock(&self.seen).2;
        let shared = lock(&self.shared);
        shared.loaded.cast(from, way, SIGHT, clear, ceiling)
    }

    /// Dünya noktasının ekrandaki yeri; kameranın arkasındaysa `None`. Ekranın dışına düşebilir.
    pub fn project(&self, point: [f64; 3]) -> Option<Spot> {
        let (view, size, _) = *lock(&self.seen);
        let view = view?;
        let point = DVec3::from(point);
        let (at, _) = view.project(point)?;
        let to = point - view.eye;
        let distance = to.length();
        let hit = self.cast(view.eye, to / distance, false);
        Some(Spot {
            at: [at.x as f32 * size.width, at.y as f32 * size.height],
            distance: distance as f32,
            hidden: hit.is_some_and(|h| h.distance < distance - 0.9),
        })
    }

    /// Ekran noktasındaki blok (su ve cam dahil).
    pub fn pick(&self, at: [f32; 2]) -> Option<Hit> {
        let (eye, way) = self.ray(at)?;
        self.cast(eye, way, true)
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        // Kanal kapanınca döngü biter.
        // Karo hazırlayan da kanalı tutar: önce o bırakılır, sıradaki karoları atlar.
        lock(&self.shared).epoch += 1;
        self.press.take();
        self.orders = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Karoların küçültülmüş kopyalarını üretir; çizim iş parçacığına hazır verir.
fn press(inbox: &Receiver<Raw>, orders: &Sender<Order>, shared: &Mutex<Shared>) {
    for raw in inbox {
        let fresh = move |shared: &Shared| shared.epoch == raw.epoch;
        let sheet = fresh(&lock(shared))
            .then(|| Sheet::new(&raw.image))
            .flatten();
        let place = raw.place;
        let order = move |s: &mut Studio| {
            let eye = s.mover.now.eye();
            let held = |shared: &Shared| fresh(shared) && shared.drapes.contains_key(&place);
            if !held(&lock(&s.shared)) {
                return;
            }
            let Some(sheet) = sheet else {
                s.renderer.drapes().drop(place);
                return;
            };
            let sharp = s.renderer.put_drape(place, &sheet, eye);
            lock(&s.shared).drapes.insert(place, sharp);
        };
        if orders.send(Order::Do(Box::new(order))).is_err() {
            return;
        }
    }
}

/// Yarıçap içinde eksik parçalar, yakından uzağa; arkada kalanlar sonra.
fn missing(
    shared: &Shared,
    around: Place,
    radius: i32,
    side: i32,
    have: impl Fn(Place) -> bool,
) -> Vec<Place> {
    let side = f64::from(side);
    let mut out: Vec<(f64, Place)> = Vec::new();
    for i in -radius..=radius {
        for j in -radius..=radius {
            let place = (around.0 + i, around.1 + j);
            if i * i + j * j > radius * radius || have(place) {
                continue;
            }
            let middle = DVec2::new(f64::from(place.0) + 0.5, f64::from(place.1) + 0.5) * side;
            let to = middle - DVec2::new(shared.focus.x, shared.focus.z);
            let behind = to.dot(DVec2::new(shared.ahead.x, shared.ahead.z)) < -side;
            out.push((to.length() * if behind { 1.7 } else { 1.0 }, place));
        }
    }
    out.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    out.into_iter().map(|(_, place)| place).collect()
}

/// Çizim iş parçacığının durumu.
struct Studio {
    renderer: Renderer,
    shared: Arc<Mutex<Shared>>,
    notify: Option<Notify>,
    size: Size,
    mover: Mover,
    guard: Guard,
    clearance: f64,
    world: World,
    hour: f32,
    hour_goal: f32,
    animate: bool,
    time: f64,
    ceiling: Option<f64>,
    queue: VecDeque<(Place, Piece)>,
    far_queue: VecDeque<(Place, Piece)>,
    /// Görüntünün sise eridiği uzaklık; kaba parçalar gelince ağır ağır açılır.
    reach: f64,
    tuner: Tuner,
    crowd: Crowd,
    /// İşlenen komut sayısı.
    done: u64,
    frame_ms: f32,
    delivered: Instant,
}

struct Flying {
    pending: Pending,
    view: View,
    gliding: bool,
    settled: bool,
    /// Bu kareye giren komut sayısı.
    done: u64,
    people: Vec<(u64, DVec3)>,
    since: Instant,
}

/// Kişinin (ya da gideceği yolun) görüş alanında olup olmadığı; gölgesi ve bir adımı payıyla.
fn near_sight(view: &View) -> impl Fn(DVec3, DVec3) -> bool {
    const PAD: DVec3 = DVec3::new(5.0, 3.0, 5.0);
    let (planes, eye) = (view.planes(), view.eye);
    move |low, high| in_sight(&planes, eye, (low - PAD, high + PAD))
}

fn run(inbox: &Receiver<Order>, shared: &Arc<Mutex<Shared>>, size: Size) {
    let mut tuner = None;
    let theirs = shared.clone();
    let opened = Renderer::open(
        |software| *tuner.insert(Tuner::new(software)).detail(),
        move |why| {
            lock(&theirs).trouble.get_or_insert(why);
        },
    );
    let renderer = match opened {
        Ok(renderer) => renderer,
        Err(why) => {
            lock(shared).trouble = Some(why);
            // Haber verilecek kişi birazdan gelebilir.
            while let Ok(order) = inbox.recv() {
                drop(order);
            }
            return;
        }
    };
    let mut studio = Studio {
        renderer,
        shared: shared.clone(),
        notify: None,
        size,
        mover: Mover::default(),
        guard: Guard::default(),
        clearance: 60.0,
        world: World::Overworld,
        hour: 0.42,
        hour_goal: 0.42,
        animate: true,
        time: 0.0,
        ceiling: None,
        queue: VecDeque::new(),
        far_queue: VecDeque::new(),
        reach: 0.0,
        tuner: tuner.unwrap_or_else(|| Tuner::new(true)),
        crowd: Crowd::default(),
        done: 0,
        frame_ms: 0.0,
        delivered: Instant::now(),
    };
    studio.mover.jump(Pose::default());
    studio.retune();
    if let Err(why) = studio.work(inbox) {
        lock(shared).trouble.get_or_insert(why);
        if let Some(notify) = &studio.notify {
            notify();
        }
    }
}

impl Studio {
    /// Bakılan yere uzaklık: yakınlaştırma ve sürükleme adımı buna göre.
    fn reach(&self) -> f64 {
        if !self.mover.flying() {
            return self.mover.now.distance.max(4.0);
        }
        let (eye, way) = (self.mover.now.eye(), self.mover.now.forward());
        let shared = lock(&self.shared);
        let hit = shared.loaded.cast(eye, way, SIGHT, true, self.ceiling);
        hit.map_or(90.0, |h| h.distance).max(4.0)
    }

    fn retune(&mut self) {
        let detail = *self.tuner.detail();
        self.renderer.set_detail(detail);
        let mut shared = lock(&self.shared);
        shared.radius = detail.radius;
        shared.far_radius = detail.far;
        shared.stats.quality = detail.level;
        shared.stats.adapter = self.renderer.adapter.name.clone();
        shared.stats.backend = self.renderer.adapter.backend.to_string();
    }

    fn forget(&mut self, place: Place) {
        self.queue.retain(|(p, _)| *p != place);
        self.renderer.drop(place);
    }

    /// Sıradaki parçaları süre yettiğince yükler; yüklendiyse `true`.
    fn upload(&mut self) -> bool {
        let start = Instant::now();
        let limit = UPLOAD.max(Duration::from_secs_f32(self.frame_ms / 2000.0));
        let mut any = false;
        while let Some((place, piece)) = self.queue.pop_front() {
            let mut ready = Prepared::new(&piece);
            let cells = std::mem::replace(&mut ready.cells, crate::scene::Cells::empty());
            {
                let mut shared = lock(&self.shared);
                // Bu arada bırakıldıysa boşuna yükleme.
                let Some(slot) = shared.loaded.near.get_mut(&place) else {
                    continue;
                };
                *slot = Some(Arc::new(cells));
            }
            self.renderer.put(place, ready);
            any = true;
            if start.elapsed() > limit {
                break;
            }
        }
        // Önce yakın çevre: kaba parçalar kalan süreyi alır, ama hiç beklemez de kalmaz.
        while start.elapsed() < limit || !any {
            let Some((place, piece)) = self.far_queue.pop_front() else {
                break;
            };
            let mut ready = Distant::new(&piece);
            let rest = crate::scene::Heights::empty(ready.heights.draped);
            let heights = std::mem::replace(&mut ready.heights, rest);
            {
                let mut shared = lock(&self.shared);
                let Some(slot) = shared.loaded.far.get_mut(&place) else {
                    continue;
                };
                *slot = Some(Arc::new(heights));
            }
            self.renderer.put_far(place, ready);
            any = true;
        }
        any
    }

    /// Kaba parçalar geldikçe görüşü ufka doğru açar; sürüyorsa `true`.
    fn open_up(&mut self, dt: f64) -> bool {
        let detail = self.tuner.detail();
        let near = f64::from(detail.radius * SIDE);
        let far = f64::from(detail.far * FAR_SIDE);
        let open = self.renderer.far_places().next().is_some();
        let want = if open { far.max(near) } else { near };
        let gap = want - self.reach;
        if self.reach == 0.0 || gap.abs() < 1.0 {
            self.reach = want;
            return false;
        }
        self.reach += gap * (1.0 - (-2.5 * dt).exp());
        true
    }

    /// Görüşün epey dışında kalanları bırakır.
    fn tidy(&mut self) {
        let mut shared = lock(&self.shared);
        let (x, z) = place_of(shared.focus.x, shared.focus.z);
        let keep = shared.radius + 3;
        let far = |p: Place| {
            let (i, j) = (i64::from(p.0 - x), i64::from(p.1 - z));
            i * i + j * j > i64::from(keep) * i64::from(keep)
        };
        shared.loaded.near.retain(|place, _| !far(*place));
        self.queue.retain(|(place, _)| !far(*place));
        let (x, z) = far_place(shared.focus);
        let keep = shared.far_radius + 1;
        let beyond = |p: Place| {
            let (i, j) = (i64::from(p.0 - x), i64::from(p.1 - z));
            i * i + j * j > i64::from(keep) * i64::from(keep)
        };
        shared.loaded.far.retain(|place, _| !beyond(*place));
        self.far_queue.retain(|(place, _)| !beyond(*place));
        let gone: Vec<Place> = self.renderer.far_places().filter(|p| beyond(*p)).collect();
        for place in gone {
            self.renderer.drop_far(place);
        }
        shared.drapes.retain(|place, _| !beyond(*place));
        let drapes = self.renderer.drapes();
        let gone: Vec<Place> = drapes.places().filter(|p| beyond(*p)).collect();
        for place in gone {
            drapes.drop(place);
        }
        // Tam boyu yakındakine kaptıran karo yeniden istenebilsin.
        for (place, sharp) in &mut shared.drapes {
            if *sharp && drapes.lost_sharp(*place) {
                *sharp = false;
            }
        }
        let gone: Vec<Place> = self.renderer.places().filter(|p| far(*p)).collect();
        for place in gone {
            self.renderer.drop(place);
        }
    }

    fn turn_clock(&mut self, dt: f64) -> bool {
        let gap = (self.hour_goal - self.hour + 0.5).rem_euclid(1.0) - 0.5;
        if gap == 0.0 {
            return false;
        }
        self.hour = if gap.abs() < 5e-5 || !self.animate {
            self.hour_goal
        } else {
            (self.hour + gap * (1.0 - (-5.0 * dt).exp()) as f32).rem_euclid(1.0)
        };
        true
    }

    /// Yeni kare gerekiyorsa `true`.
    fn obey(&mut self, order: Order) -> bool {
        match order {
            Order::Do(work) => {
                work(self);
                self.done += 1;
                true
            }
            Order::People(people) => {
                self.done += 1;
                let live = lock(&self.shared).live;
                let now = Instant::now();
                match live {
                    Some((view, _)) => self.crowd.set(people, now, near_sight(&view)),
                    None => self.crowd.set(people, now, |_, _| true),
                }
            }
            Order::Taken => false,
        }
    }

    fn work(&mut self, inbox: &Receiver<Order>) -> Result<(), String> {
        let mut flying: VecDeque<Flying> = VecDeque::new();
        let mut dirty = true;
        let mut moving = false;
        let mut last = Instant::now();
        let mut drawn_at = Instant::now();
        loop {
            loop {
                match inbox.try_recv() {
                    Ok(order) => dirty |= self.obey(order),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return Ok(()),
                }
            }
            if let Some(why) = lock(&self.shared).trouble.clone() {
                return Err(why);
            }
            while let Some(first) = flying.front() {
                let Some(image) = self.renderer.collect(&first.pending, None)? else {
                    break;
                };
                let done = flying.pop_front().expect("az önce bakıldı");
                self.deliver(done, image);
            }

            let taken = lock(&self.shared).latest.is_none();
            let calm = self.animate && (self.renderer.water_seen || self.renderer.people_seen);
            let due = calm && drawn_at.elapsed() >= CALM_STEP;
            let wants =
                dirty || moving || due || !self.queue.is_empty() || !self.far_queue.is_empty();
            if taken && wants && flying.len() < FLIGHT {
                let now = Instant::now();
                // Uzun duraklamadan sonra kamera sıçramasın.
                let dt = if moving {
                    (now - last).as_secs_f64().min(0.1)
                } else {
                    1.0 / 60.0
                };
                last = now;
                drawn_at = now;
                let shot;
                (shot, moving) = self.advance(dt);
                dirty = false;
                flying.push_back(shot);
                continue;
            }
            if let Some(first) = flying.front() {
                let wait = Some(Duration::from_millis(50));
                if let Some(image) = self.renderer.collect(&first.pending, wait)? {
                    let done = flying.pop_front().expect("az önce bakıldı");
                    self.deliver(done, image);
                }
                continue;
            }
            // Yapacak bir şey yok: yeni iş gelene (ya da su kıpırdayana) kadar uyu.
            let order = if calm && taken {
                let left = CALM_STEP.saturating_sub(drawn_at.elapsed());
                match inbox.recv_timeout(left) {
                    Ok(order) => Some(order),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                }
            } else {
                match inbox.recv() {
                    Ok(order) => Some(order),
                    Err(_) => return Ok(()),
                }
            };
            if let Some(order) = order {
                dirty |= self.obey(order);
            }
        }
    }

    /// Dünyayı bir adım ilerletip kareyi yollar; kıpırdayan bir şey kaldıysa `true`.
    fn advance(&mut self, dt: f64) -> (Flying, bool) {
        let since = Instant::now();
        self.time = (self.time + if self.animate { dt } else { 0.0 }) % 7200.0;
        let mut moving = self.mover.step(dt, self.clearance);
        moving |= self.turn_clock(dt) | self.upload();
        moving |= self.renderer.grow(dt as f32);
        moving |= !self.queue.is_empty() || !self.far_queue.is_empty();
        moving |= self.open_up(dt);

        let safe = {
            let shared = lock(&self.shared);
            let open = self.ceiling.is_some();
            self.guard.step(&mut self.mover, &shared.loaded, open, dt)
        };
        self.clearance = safe.clearance;
        moving |= safe.busy;
        let pose = safe.pose;
        let view = View::new(&pose, safe.lift, self.size.aspect());
        let focus = if self.mover.flying() {
            view.eye
        } else {
            pose.pivot
        };
        {
            let mut shared = lock(&self.shared);
            shared.focus = focus;
            shared.ahead = view.forward;
            shared.live = Some((view, pose));
            if !self.crowd.is_empty() {
                let light = |at| shared.loaded.light(at);
                moving |= self.crowd.step(dt, since, light, near_sight(&view));
            }
        }
        self.tidy();
        let sky = Sky::new(self.world, self.hour);
        let pending = self.renderer.draw(&Shot {
            view,
            sky: &sky,
            time: self.time as f32,
            crowd: &self.crowd,
            focus,
            reach: self.reach,
            ceiling: self.ceiling,
            glowing: self.world != World::Overworld,
            size: self.size.pixels(),
        });
        let flying = Flying {
            pending,
            view,
            gliding: self.mover.gliding(),
            settled: !moving,
            done: self.done,
            people: self.crowd.iter().map(|w| (w.person.id, w.at)).collect(),
            since,
        };
        (flying, moving)
    }

    fn deliver(&mut self, done: Flying, image: RgbaImage) {
        // Önceki karenin arkasında beklenen süre bu karenin yükü değildir.
        let now = Instant::now();
        let ms = (now - done.since.max(self.delivered)).as_secs_f32() * 1000.0;
        self.delivered = now;
        // İki kare tek bakışta birlikte toplanabilir; ortalama ikisinin yükünü paylaştırır.
        let ms = (ms + std::mem::replace(&mut self.frame_ms, ms)) * 0.5;
        {
            let mut shared = lock(&self.shared);
            shared.stats.frame_ms = ms;
            shared.stats.pieces = self.renderer.places().count();
            shared.stats.quads = self.renderer.drawn;
            let frame = Frame {
                image,
                gliding: done.gliding,
                settled: done.settled,
                moving: !done.settled,
            };
            shared.latest = Some(Done {
                frame,
                view: done.view,
                orders: done.done,
                people: done.people,
            });
        }
        if self.tuner.note(ms) {
            self.retune();
        }
        if let Some(notify) = &self.notify {
            notify();
        }
    }
}

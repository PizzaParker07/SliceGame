//! Haritanın 3B hâli: aynı yere yumuşakça inilir, uçulur, oyuncular üstünde görünür.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Context, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, ScrollEvent, SharedString, Window, div, prelude::*, px,
};
use slice_3d::{DVec3, Person, Pose, Quality, Size, Steer, Viewer, World as Sky};
use slice_proto::{Ask, ServerId, Textures, Tile, World, solid::Piece};

use crate::{
    art::{Picture, figure},
    icons::icon,
    link::{Link, Skin},
    live::{Status, WORLDS, older, seed},
    map::Spot,
    motion::rise,
    shell::Shell,
    sound::{self, Sound, Taps},
    tiles::CLOSE,
    ui::{LIME, bar, bold, c, pill, soft, tip, white},
};

/// Aynı anda servisten istenen en çok parça.
const ROAD: usize = 6;
/// Aynı anda yolda olabilecek zemin karosu.
const DRAPES: usize = 6;
/// Gün saatleri: öğle, gün batımı, gece.
const HOURS: [(f32, &str, &str); 3] = [
    (0.42, "sun", "Gündüz"),
    (0.755, "sun-horizon", "Gün batımı"),
    (0.02, "moon", "Gece"),
];

/// Parçanın yeri; `true` ise 128 blokluk uzak parça.
type Spotted = ((i32, i32), bool);

/// Açık 3B görünüm.
pub struct Deep {
    viewer: Viewer,
    pub picture: Option<Picture>,
    server: ServerId,
    world: World,
    queue: Queue,
    /// Yoldaki zemin karoları ve alınamayanların yeniden isteneceği an.
    drapes: HashSet<(i32, i32)>,
    bare: HashMap<(i32, i32), u32>,
    hour: usize,
    /// Haritaya dönülüyor; geçiş bitince kapanır.
    leaving: bool,
    lifting: bool,
    held: HashSet<String>,
    drag: Option<(gpui::Point<gpui::Pixels>, bool)>,
    size: Size,
    /// İniş: yakın parçalar gelene kadar altta 2B harita durur. Bakılacak yer, ölçek ve son an.
    landing: Option<([f64; 3], f64, u32)>,
    /// Yeni dokular yolda; eski atlasa göre örülmüş parça istenmez.
    waiting: bool,
    /// Atlas alınamadıysa yeniden isteneceği tur.
    pub retry: u32,
    /// Oyuncuların görünümleri; `Err`: yok ya da yolda, o turdan sonra yeniden sorulur.
    skins: HashMap<SharedString, Result<Skin, u32>>,
    /// Görünümü olmayanlara çizdiklerimiz; yüzleri simgelerindekiyle aynıdır.
    figures: HashMap<SharedString, Arc<image::RgbaImage>>,
    /// Kareler art arda geliyor: bu ana kadar ekran her tazelenişte bakar.
    awake: Instant,
}

fn sky(world: World) -> Sky {
    match world {
        World::Overworld => Sky::Overworld,
        World::Nether => Sky::Nether,
        World::End => Sky::End,
    }
}

/// Basılı tuşlardan yön. Yön tuşları da çalışır.
fn steer(held: &HashSet<String>) -> Steer {
    let on = |keys: &[&str]| f32::from(u8::from(keys.iter().any(|k| held.contains(*k))));
    Steer {
        forward: on(&["w", "up"]) - on(&["s", "down"]),
        right: on(&["d", "right"]) - on(&["a", "left"]),
        up: on(&["space", "e"]) - on(&["q", "c"]),
        fast: held.contains("shift"),
    }
}

fn before_textures(version: &str) -> bool {
    older(version, 5)
}

/// 2B karonun kapladığı 3B parçalar.
fn pieces(tile: Tile) -> impl Iterator<Item = (i32, i32)> {
    let side = 128 / slice_proto::solid::SIDE;
    let (x, z) = (tile.x * side, tile.z * side);
    (0..side * side).map(move |i| (x + i % side, z + i / side))
}

/// Haberdeki karoların eskittiği parçalar. Az önce değişen bloklarda parçalar tek tek yazar; ufuk
/// o zaman beklemez, uzak zoom'ların seyrek haberiyle yenilenir.
fn changed(tiles: &[Tile]) -> HashSet<Spotted> {
    let precise = tiles.iter().any(|t| t.zoom == CLOSE);
    let each = tiles.iter().flat_map(|tile| -> Vec<Spotted> {
        let far = ((tile.x, tile.z), true);
        match tile.zoom {
            CLOSE => vec![((tile.x, tile.z), false)],
            0 if precise => Vec::new(),
            0 => pieces(*tile).map(|at| (at, false)).chain([far]).collect(),
            1 => (0..4)
                .map(|i| ((tile.x * 2 + i % 2, tile.z * 2 + i / 2), true))
                .collect(),
            _ => Vec::new(),
        }
    });
    each.collect()
}

impl Deep {
    /// Karolar değişince üstlerindeki parçalar yeniden istenir.
    pub fn stale(&mut self, world: World, tiles: &[Tile]) {
        if world == self.world {
            self.queue.stale.extend(changed(tiles));
        }
    }

    pub fn arrive(
        &mut self,
        (server, world): (&ServerId, World),
        at: Spotted,
        got: Result<Option<Piece>, ()>,
        turn: u32,
    ) {
        if (server, world) != (&self.server, self.world) {
            return;
        }
        // Dokular değişmeden önce istenmiş parça artık yanlıştır.
        if !self.queue.arrive(at) {
            return;
        }
        match got {
            // Dünyada olmayan yer boş sayılır; üretilince karo haberiyle yeniden istenir.
            Ok(piece) => {
                let ((x, z), piece) = (at.0, piece.unwrap_or_default());
                if at.1 {
                    self.viewer.put_far(x, z, piece);
                } else {
                    self.viewer.put(x, z, piece);
                }
            }
            Err(()) => {
                self.queue.failed.insert(at, turn + 60);
            }
        }
    }

    pub fn drape(
        &mut self,
        server: &ServerId,
        at: (i32, i32),
        got: Result<Option<image::RgbaImage>, ()>,
        turn: u32,
    ) {
        if *server != self.server || !self.drapes.remove(&at) {
            return;
        }
        match got {
            Ok(image) => {
                self.bare.remove(&at);
                self.viewer.put_drape(at.0, at.1, image.unwrap_or_default());
            }
            Err(()) => {
                self.bare.insert(at, turn + 60);
            }
        }
    }

    pub fn atlas(&mut self, server: &ServerId, atlas: image::RgbaImage) {
        if *server == self.server {
            self.waiting = false;
            // Eski parçalar eski atlasa göre örülmüştü.
            self.viewer.clear();
            self.queue = Queue::default();
            self.viewer.set_atlas(atlas);
        }
    }

    /// Ekranın çizilmesini gerektiren bir şey var mı?
    pub fn has_news(&self) -> bool {
        self.leaving || self.viewer.has_news()
    }

    pub fn new_textures(&mut self) {
        self.waiting = true;
        self.queue.road.clear();
    }

    /// Bağlantı koptu. Yoldakilerden ekranda olanlar değiştiği için istenmişti.
    pub fn forget_asks(&mut self) {
        let lost = std::mem::take(&mut self.queue.road);
        self.queue.stale.extend(lost);
        self.drapes.clear();
    }

    pub fn skin(&mut self, name: SharedString, got: Option<Skin>, turn: u32) {
        // Hesabı yoksa da Mojang'a ulaşılamadıysa da birkaç dakika sade kıyafetle durur.
        self.skins.insert(name, got.ok_or(turn + 5400));
    }

    /// Görünümü verir; ilk soruşta ister.
    fn skin_of(&mut self, link: &Link, name: &SharedString, turn: u32) -> Option<Skin> {
        match self.skins.get(name) {
            Some(Ok(skin)) => return Some(skin.clone()),
            Some(Err(until)) if *until > turn => return None,
            _ => {}
        }
        self.skins.insert(name.clone(), Err(turn + 1800));
        link.skin(name.clone());
        None
    }

    fn ask(&mut self, link: &Link, turn: u32) {
        if self.waiting {
            return;
        }
        // Zemin karoları; Minecraft'ta istenmez.
        for at in self.viewer.wanted_drapes() {
            if self.drapes.len() >= DRAPES {
                break;
            }
            let late = self.bare.get(&at).is_some_and(|until| *until > turn);
            if !late && self.drapes.insert(at) {
                link.drape(self.server.clone(), at);
            }
        }
        let near = self.viewer.wanted();
        // Ufuk yakın parçalar bitmeye yaklaşınca gelir.
        let far = if near.len() < ROAD {
            self.viewer.wanted_far()
        } else {
            Vec::new()
        };
        let missing = near.into_iter().map(|at| (at, false));
        let missing = missing.chain(far.into_iter().map(|at| (at, true)));
        let eye = self
            .viewer
            .pose()
            .map_or([0.0; 2], |p| [p.pivot.x, p.pivot.z]);
        let viewer = &self.viewer;
        let shown = |((x, z), far): Spotted| match far {
            true => viewer.has_far(x, z),
            false => viewer.has(x, z),
        };
        for at in self.queue.next(missing, shown, eye, turn) {
            link.solid(self.server.clone(), self.world, at.0, at.1);
        }
    }
}

/// Servisten istenecek parçaların sırası.
#[derive(Default)]
struct Queue {
    /// Yolda olanlar.
    road: HashSet<Spotted>,
    /// Alınamayanlar ve yeniden denenecekleri tur.
    failed: HashMap<Spotted, u32>,
    /// Değişen ama ekranda eski hâliyle duran parçalar; istenene kadar burada kalır.
    stale: HashSet<Spotted>,
}

impl Queue {
    /// `false`: yanıt artık beklenmiyor.
    fn arrive(&mut self, at: Spotted) -> bool {
        self.road.remove(&at)
    }

    /// Şimdi istenecekler; yola çıkmış sayılırlar. `missing`: hiç yüklenmemişler, sıralı.
    /// `shown`: parça hâlâ görünümde mi? `eye`: bakılan yer, blok.
    fn next(
        &mut self,
        missing: impl Iterator<Item = Spotted>,
        shown: impl Fn(Spotted) -> bool,
        eye: [f64; 2],
        turn: u32,
    ) -> Vec<Spotted> {
        self.failed.retain(|_, until| *until > turn);
        // Bırakılmış parça yaklaşınca zaten yeniden istenir. Yoldakinin yanıtı değişiklikten
        // önce örülmüş olabilir: gelince bir daha istenir.
        let road = &self.road;
        self.stale.retain(|at| road.contains(at) || shown(*at));
        let free = |at: &Spotted| !self.road.contains(at) && !self.failed.contains_key(at);

        let mut stale: Vec<_> = self.stale.iter().copied().filter(free).collect();
        let away = |((x, z), far): Spotted| {
            let side = if far {
                128.0
            } else {
                f64::from(slice_proto::solid::SIDE)
            };
            let gap = |at: i32, eye: f64| (f64::from(at) + 0.5) * side - eye;
            gap(x, eye[0]).hypot(gap(z, eye[1]))
        };
        stale.sort_by(|a, b| (a.1.cmp(&b.1)).then(away(*a).total_cmp(&away(*b))));
        let missing: Vec<_> = missing.filter(free).take(ROAD).collect();

        let room = ROAD.saturating_sub(self.road.len());
        // Uçarken değişenler yeni yerlerin, onlar da değişenlerin önünü kesmesin.
        let share = if missing.is_empty() {
            room
        } else {
            room.div_ceil(2)
        };
        let spare = room.saturating_sub(missing.len());
        let mut next: Vec<_> = stale.into_iter().take(share.max(spare)).collect();
        next.extend(missing);
        next.truncate(room);
        for at in &next {
            self.stale.remove(at);
            self.road.insert(*at);
        }
        next
    }
}

impl Shell {
    pub fn deep(&self) -> Option<&Deep> {
        self.live.as_ref()?.deep.as_ref()
    }

    /// Haritanın baktığı yere iner.
    pub fn dive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (view, area, dim) = (self.view(), self.area, self.dim);
        // Zemini bilmiyoruz; oradaki bir oyuncunun yüksekliği iyi bir tahmindir.
        let near = self
            .here()
            .into_iter()
            .map(|i| self.people[i].height)
            .next();
        let ground = near.unwrap_or(if self.on_rust() {
            20.0
        } else {
            [70.0, 60.0, 62.0][dim]
        });
        let Some(live) = &mut self.live else { return };
        let Some(server) = live.current.clone() else {
            return;
        };
        let size = Size {
            width: area.0,
            height: area.1,
            scale: window.scale_factor(),
        };
        let viewer = Viewer::start(size);
        viewer.set_quality(Quality::High);
        viewer.set_world(sky(WORLDS[dim]));
        viewer.set_hour(HOURS[0].0);
        let center = [
            f64::from(view.center.0),
            f64::from(ground),
            f64::from(view.center.1),
        ];
        let per_pixel = f64::from(1.0 / view.scale);
        viewer.land(center, per_pixel);
        live.link.atlas(server.clone());
        live.deep = Some(Deep {
            viewer,
            picture: None,
            server,
            world: WORLDS[dim],
            queue: Queue::default(),
            drapes: HashSet::new(),
            bare: HashMap::new(),
            hour: 0,
            leaving: false,
            lifting: false,
            held: HashSet::new(),
            drag: None,
            size,
            landing: Some((center, per_pixel, self.turn + 120)),
            waiting: true,
            retry: u32::MAX,
            skins: HashMap::new(),
            figures: HashMap::new(),
            awake: Instant::now(),
        });
        window.focus(&self.wings, cx);
        sound::play(Sound::Open);
    }

    /// Haritaya döner: kamera yükselir, sonra 2B görünür.
    pub fn surface(&mut self) {
        let area = self.area;
        let dim = self.dim;
        let Some(deep) = self.live.as_mut().and_then(|l| l.deep.as_mut()) else {
            return;
        };
        if deep.leaving {
            return;
        }
        deep.leaving = true;
        let hit = deep.viewer.pick([area.0 * 0.5, area.1 * 0.5]);
        // Haritaya, 3B'de görülen kadar yer sığsın.
        let far = deep.viewer.pose().map_or(150.0, |p| p.distance as f32);
        let scale = (900.0 / far.max(1.0)).clamp(1.2, 9.0);
        if let Some(hit) = hit {
            let [x, y, z] = hit.block.map(f64::from);
            self.views[dim].center = (x as f32, z as f32);
            self.views[dim].scale = scale;
            deep.viewer.lift([x, y, z], f64::from(1.0 / scale));
            deep.lifting = true;
        }
        sound::play(Sound::Open);
    }

    pub fn close_deep(&mut self) {
        if let Some(live) = &mut self.live
            && let Some(deep) = live.deep.take()
        {
            live.tiles.discard(deep.picture);
        }
    }

    /// Her karede: yeni resmi alır, eksik parçaları ister. Sonraki tazelenişte de bakılacaksa
    /// `true`; durgun görünümü `has_news` uyandırır.
    pub fn deep_step(&mut self, window: &Window) -> bool {
        let (area, turn) = (self.area, self.turn);
        let Some(live) = &mut self.live else {
            return false;
        };
        let online = live.status == Status::Online;
        let current = live.current.clone();
        let Some(deep) = &mut live.deep else {
            return false;
        };
        let size = Size {
            width: area.0,
            height: area.1,
            scale: window.scale_factor(),
        };
        if size != deep.size {
            deep.size = size;
            deep.viewer.resize(size);
        }
        let mut done = deep.leaving && !deep.lifting || current.as_ref() != Some(&deep.server);
        if let Some(why) = deep.viewer.trouble() {
            done = true;
            self.notice = Some((
                format!("3B görünüm açılamadı: {why}").into(),
                self.clock + 9,
            ));
        }
        if let Some(frame) = deep.viewer.frame() {
            done |= deep.leaving && !frame.gliding;
            if frame.moving {
                deep.awake = Instant::now() + Duration::from_millis(250);
            }
            let new = std::sync::Arc::new(gpui::RenderImage::new([image::Frame::new(frame.image)]));
            if let Some((center, per_pixel, late)) = deep.landing {
                if deep.viewer.loaded_near() > 0.9 || turn > late {
                    // Artık gösterecek dünya var: iniş baştan, haritayla örtüşerek başlar.
                    deep.viewer.land(center, per_pixel);
                    deep.landing = None;
                }
                live.tiles.discard(Some(new));
            } else {
                let old = deep.picture.replace(new);
                live.tiles.discard(old);
            }
        }
        if done {
            self.close_deep();
            return true;
        }
        if online && let Some(deep) = &mut live.deep {
            if turn > deep.retry {
                deep.retry = u32::MAX;
                live.link.atlas(deep.server.clone());
            }
            deep.ask(&live.link, turn);
        }
        live.deep.as_ref().is_some_and(|d| d.awake > Instant::now())
    }

    /// Bu dünyadaki oyuncuları gövdeleriyle gösterir. Liste değişmediyse görünüm bir şey yapmaz.
    pub fn deep_people(&mut self) {
        let (rust, turn) = (self.on_rust(), self.turn);
        let who: Vec<usize> = self.online().collect();
        let Some(live) = &mut self.live else { return };
        let Some(deep) = &mut live.deep else { return };
        let mut people = Vec::new();
        for i in who {
            let person = &self.people[i];
            if !person.placed || WORLDS[person.dim] != deep.world {
                continue;
            }
            // Rust'ta görünüm dosyası yoktur; gövde giydikleriyle çizilir.
            let skin = (!rust)
                .then(|| deep.skin_of(&live.link, &person.name, turn))
                .flatten();
            let slim = skin.as_ref().is_some_and(|s| s.1);
            let drawn = || {
                let figures = &mut deep.figures;
                let place = figures.entry(person.name.clone());
                let figure = place.or_insert_with(|| Arc::new(figure(seed(&person.name))));
                figure.clone()
            };
            let skin = skin.map(|s| s.0);
            people.push(Person {
                wear: rust.then(|| crate::wear::of(person)),
                id: i as u64,
                track: person.track.clone(),
                slim,
                skin: skin.or_else(|| (!rust).then(drawn)),
                picked: self.selected == Some(i),
            });
        }
        deep.viewer.set_people(people);
    }

    /// 3B'de tıklanan oyuncunun yanına süzülür. Zaten yakınsa yalnız ona döner.
    pub fn visit(&self, i: usize) {
        let Some(deep) = self.deep().filter(|d| d.picture.is_some()) else {
            return;
        };
        let (Some([x, y, z]), Some(from)) = (deep.viewer.person_at(i as u64), deep.viewer.pose())
        else {
            return;
        };
        let far = from.distance > 30.0;
        deep.viewer.glide(
            Pose {
                pivot: DVec3::new(x, y + 1.1, z),
                pitch: if far { 0.34 } else { from.pitch },
                distance: if far { 7.0 } else { from.distance },
                ..from
            },
            if far { 1.6 } else { 0.6 },
        );
    }

    /// Oyuncunun simgesinin yeri: 3B'de gövdenin başının üstü, haritada durduğu yer.
    pub fn spot_of_person(&self, i: usize) -> Option<Spot> {
        let body = self.deep().filter(|d| d.picture.is_some());
        let body = body.and_then(|d| Some((d, d.viewer.person_at(i as u64)?)));
        let Some((deep, [x, y, z])) = body else {
            return self.spot_of(self.walkers[i].at, self.people[i].height);
        };
        let spot = deep.viewer.project([x, y + 2.0, z])?;
        // Simge ve altındaki ad gövdenin üstünde kalsın.
        Some((spot.at[0], spot.at[1] - 48.0))
    }

    /// Dünya noktasının ekrandaki yeri; 3B kapalıyken haritadaki yeri.
    pub fn spot_of(&self, at: Spot, height: f32) -> Option<Spot> {
        let Some(deep) = self.deep().filter(|d| d.picture.is_some()) else {
            return Some(self.view().place(at, self.area));
        };
        let point = [f64::from(at.0), f64::from(height) + 2.3, f64::from(at.1)];
        let spot = deep.viewer.project(point)?;
        Some((spot.at[0], spot.at[1]))
    }

    /// Fareyi ve tuşları dinleyen katman; resmin kendisi arka planda çizilir.
    pub fn deep_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let grab = |right: bool| {
            move |this: &mut Self,
                  e: &MouseDownEvent,
                  window: &mut Window,
                  cx: &mut Context<Self>| {
                window.focus(&this.wings, cx);
                if let Some(deep) = this.live.as_mut().and_then(|l| l.deep.as_mut()) {
                    deep.drag = Some((e.position, right));
                }
            }
        };
        let keys = |this: &mut Self, key: &str, down: bool| {
            if let Some(deep) = this.live.as_mut().and_then(|l| l.deep.as_mut()) {
                let changed = if down {
                    deep.held.insert(key.to_owned())
                } else {
                    deep.held.remove(key)
                };
                if changed {
                    deep.viewer.steer(steer(&deep.held));
                }
            }
        };
        div()
            .id("deep")
            .track_focus(&self.wings)
            .absolute()
            .size_full()
            .on_mouse_down(MouseButton::Left, cx.listener(grab(false)))
            .on_mouse_down(MouseButton::Right, cx.listener(grab(true)))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, _| {
                let Some(deep) = this.live.as_mut().and_then(|l| l.deep.as_mut()) else {
                    return;
                };
                let Some((last, right)) = &mut deep.drag else {
                    return;
                };
                if e.pressed_button.is_none() {
                    deep.drag = None;
                    return;
                }
                let moved = e.position - *last;
                *last = e.position;
                let (dx, dy) = (f32::from(moved.x), f32::from(moved.y));
                // Sol tuş yeri sürükler, sağ tuş bakışı döndürür.
                if *right {
                    deep.viewer.look(dx, dy);
                } else {
                    deep.viewer.pan(dx, dy);
                }
            }))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, _| {
                if let Some(deep) = this.deep() {
                    let amount = f32::from(e.delta.pixel_delta(px(40.)).y) * 0.004;
                    let at = [f32::from(e.position.x), f32::from(e.position.y)];
                    deep.viewer.zoom(amount, Some(at));
                }
            }))
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    this.surface();
                    cx.notify();
                    return;
                }
                keys(this, &e.keystroke.key, true);
                keys(this, "shift", e.keystroke.modifiers.shift);
            }))
            .on_key_up(cx.listener(move |this, e: &KeyUpEvent, _, _| {
                keys(this, &e.keystroke.key, false);
                keys(this, "shift", e.keystroke.modifiers.shift);
            }))
            .children(self.thing_pins())
            .children(self.place_pins(cx))
            .children(self.death_pins())
            .children(self.markers(cx))
            .children(self.party(cx))
            .children(self.numbers(cx))
            .children(self.power_card(cx))
            .children(self.pulse_card(cx))
            .child(self.deep_tools(cx))
            .children(self.texture_card(cx))
            .children(self.state_card(cx))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(150.))
                    .flex()
                    .justify_center()
                    .child(rise(
                        self.glass(18.).relative().px(px(18.)).py(px(9.)).child(
                            bold(14., "Sürükle: gez   Sağ tuş: bak   Tekerlek: yaklaş   WASD: uç   Esc: harita")
                                .relative(),
                        ),
                        "deep-help",
                        3,
                    ))
                    .when(self.turn > self.told + 240, |d| d.opacity(0.0)),
            )
            .into_any_element()
    }

    fn deep_tools(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let hour = self.deep().map_or(0, |d| d.hour);
        let press = |id: &'static str, glyph: &'static str, label: &'static str| {
            div()
                .id(id)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(px(42.))
                .rounded_full()
                .cursor_pointer()
                .taps()
                .hover(|s| s.bg(white(0.16)))
                .tooltip(tip(label))
                .child(icon(glyph, 21., gpui::white()))
        };
        self.glass(26.)
            .absolute()
            .right(px(28.))
            .bottom(px(28.))
            .p(px(5.))
            .child(
                press("deep-off", "map-trifold", "Haritaya dön").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.surface();
                        cx.notify();
                    },
                )),
            )
            .child(
                press("deep-hour", HOURS[hour].1, HOURS[hour].2).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(deep) = this.live.as_mut().and_then(|l| l.deep.as_mut()) {
                            deep.hour = (deep.hour + 1) % HOURS.len();
                            deep.viewer.set_hour(HOURS[deep.hour].0);
                        }
                        cx.notify();
                    },
                )),
            )
            .child(
                press("deep-turn", "arrow-clockwise", "Çevresinde dön").on_click(cx.listener(
                    |this, _, _, _| {
                        if let Some(deep) = this.deep() {
                            deep.viewer.orbit();
                        }
                    },
                )),
            )
    }

    /// Özgün dokular: kime ait olduğu, nereden ineceği ve inişi.
    pub fn texture_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let live = self.live.as_ref()?;
        let state = live.textures.as_ref()?;
        // 1.5'ten önce ayrı doku dosyası yoktu; düz renkle çizilir.
        if live.server().is_some_and(|s| before_textures(&s.minecraft)) {
            return None;
        }
        if live.no_textures && !matches!(state, Textures::Loading { .. }) {
            return None;
        }
        let card = self
            .glass(26.)
            .relative()
            .w(px(330.))
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(12.));
        let words = |text: &str| soft(14., text.to_owned()).relative();
        let load = |label: &'static str, cx: &mut Context<Self>| {
            pill("textures", label, c(LIME), c(0x10200A))
                .flex_1()
                .h(px(44.))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.order(|server| Ask::GetTextures { server });
                    cx.notify();
                }))
        };
        let later = pill("no-textures", "Böyle kalsın", white(0.14), gpui::white())
            .h(px(44.))
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(live) = &mut this.live {
                    live.no_textures = true;
                }
                cx.notify();
            }));
        let (key, card) = match state {
            Textures::Ready => return None,
            Textures::Missing => (
                "textures-ask",
                card.child(bold(19., "Özgün Minecraft dokuları").relative())
                    .child(words(
                        "Dokular Mojang'a aittir ve bilgisayarına Mojang'ın kendi adresinden iner (yaklaşık 40 MB). SliceGame'in Mojang ya da Microsoft ile bağlantısı yoktur.",
                    ))
                    .child(div().relative().flex().gap(px(8.)).child(load("İndir", cx)).child(later)),
            ),
            Textures::Loading { done } => (
                "textures-load",
                card.child(bold(17., "Dokular iniyor").relative())
                    .child(bar("textures-bar", *done, 9., c(LIME)).relative()),
            ),
            Textures::Failed { reason } => (
                "textures-fail",
                card.child(bold(17., "Dokular indirilemedi").relative())
                    .child(words(reason))
                    .child(div().relative().flex().gap(px(8.)).child(load("Yeniden dene", cx)).child(later)),
            ),
        };
        Some(
            div()
                .absolute()
                .left(px(28.))
                .bottom(px(self.low() + 102.))
                .child(rise(card, SharedString::from(key), 0))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_become_a_direction() {
        let held = |keys: &[&str]| keys.iter().map(|k| k.to_string()).collect::<HashSet<_>>();
        let flying = steer(&held(&["w", "d", "shift"]));
        assert_eq!(
            (flying.forward, flying.right, flying.fast),
            (1.0, 1.0, true)
        );
        assert_eq!(steer(&held(&["w", "s"])).forward, 0.0);
        assert_eq!(steer(&held(&["left", "space"])).right, -1.0);
    }

    #[test]
    fn only_the_oldest_versions_lack_textures() {
        assert!(before_textures("1.2.5") && before_textures("1.4.7"));
        assert!(!before_textures("1.5.2") && !before_textures("1.20.1"));
        assert!(!before_textures("26.3") && !before_textures(""));
    }

    #[test]
    fn a_tile_covers_sixteen_pieces() {
        let tile = Tile {
            zoom: 0,
            x: -1,
            z: 2,
        };
        let all: HashSet<_> = pieces(tile).collect();
        assert_eq!(all.len(), 16);
        assert!(all.contains(&(-4, 8)) && all.contains(&(-1, 11)));
    }

    /// Karo haberi gelince 16 yakın ve 1 uzak parça; hepsi ekranda.
    fn mark(queue: &mut Queue, tile: Tile) {
        queue.stale.extend(pieces(tile).map(|at| (at, false)));
        queue.stale.insert(((tile.x, tile.z), true));
    }

    #[test]
    fn every_changed_piece_is_asked_again_nearest_first() {
        let mut queue = Queue::default();
        let tile = Tile {
            zoom: 0,
            x: 0,
            z: 0,
        };
        mark(&mut queue, tile);
        // Bakılan yer karonun güneydoğusunda: (3, 3) parçası.
        let eye = [110.0, 110.0];
        let first = queue.next(std::iter::empty(), |_| true, eye, 1);
        assert_eq!((first.len(), first[0]), (ROAD, ((3, 3), false)));
        assert!(queue.next(std::iter::empty(), |_| true, eye, 2).is_empty());
        let mut asked = first.clone();
        let mut road = std::collections::VecDeque::from(first);
        while let Some(at) = road.pop_front() {
            assert!(queue.arrive(at));
            let next = queue.next(std::iter::empty(), |_| true, eye, 3);
            asked.extend(&next);
            road.extend(next);
        }
        assert_eq!(asked.len(), 17);
        assert_eq!(asked.iter().collect::<HashSet<_>>().len(), 17);
        assert_eq!(asked[16], ((0, 0), true), "ufuk en son");
    }

    #[test]
    fn a_change_during_the_trip_is_not_forgotten() {
        let mut queue = Queue::default();
        let at = ((5, -2), false);
        queue.stale.insert(at);
        let next =
            |queue: &mut Queue, turn| queue.next(std::iter::empty(), |_| true, [0.0; 2], turn);
        assert_eq!(next(&mut queue, 1), [at]);
        queue.stale.insert(at);
        assert!(next(&mut queue, 2).is_empty(), "zaten yolda");
        assert!(queue.arrive(at));
        assert_eq!(next(&mut queue, 3), [at]);
        // Alınamadı: süresi dolunca bir daha.
        assert!(queue.arrive(at));
        queue.stale.insert(at);
        queue.failed.insert(at, 60);
        assert!(next(&mut queue, 4).is_empty());
        assert_eq!(next(&mut queue, 60), [at]);
        assert!(queue.arrive(at) && !queue.arrive(at));
    }

    #[test]
    fn changes_and_new_places_share_the_road() {
        let mut queue = Queue::default();
        mark(
            &mut queue,
            Tile {
                zoom: 0,
                x: 0,
                z: 0,
            },
        );
        let missing = || (100..120).map(|x| ((x, 0), false));
        let next = queue.next(missing(), |_| true, [0.0; 2], 1);
        assert_eq!(
            next.iter().filter(|((x, _), _)| *x >= 100).count(),
            ROAD / 2
        );
        // Görünümün bıraktığı parça boşuna istenmez.
        let mut queue = Queue::default();
        mark(
            &mut queue,
            Tile {
                zoom: 0,
                x: 0,
                z: 0,
            },
        );
        let kept = ((1, 1), false);
        let next = queue.next(std::iter::empty(), |at| at == kept, [0.0; 2], 1);
        assert_eq!(next, [kept]);
        assert!(queue.stale.is_empty());
    }

    #[test]
    fn precise_news_ask_only_for_the_pieces_named() {
        let tile = |zoom, x, z| Tile { zoom, x, z };
        let all = changed(&[tile(0, 1, 0), tile(3, 0, 0)]);
        assert_eq!(all.len(), 17);
        assert!(all.contains(&((1, 0), true)) && all.contains(&((7, 3), false)));
        // Canlı bloklar: yalnızca adı geçen parça; komşu karo 2B gölge içindir.
        let one = changed(&[tile(0, 0, 0), tile(0, -1, 0), tile(CLOSE, 0, 2)]);
        assert_eq!(one, HashSet::from([((0, 2), false)]));
        // Uzak zoom'ların haberi ufku yeniler.
        let far = changed(&[tile(1, -1, 0), tile(2, -1, 0)]);
        let places = [(-2, 0), (-1, 0), (-2, 1), (-1, 1)];
        assert_eq!(far, places.map(|at| (at, true)).into_iter().collect());
    }
}

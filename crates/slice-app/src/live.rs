//! Gerçek sunucu: servisten gelen haberleri ekranın durumuna çevirir.

use std::{
    collections::HashMap,
    time::{Instant, SystemTime},
};

use gpui::{Context, SharedString};
use slice_proto::{
    Ask, Ban, Cause, Change, Death, Deed, Event, Game, GameMode, GameSettings, GameVersion, Harm,
    Item, ItemKind, Line, LineKind as Kind, MapChoice, MapInfo, Modules, Move, NewServer, Place,
    Player, Reach, Recorder, Reply, Report, RustSettings, Server, ServerId, Software, Staff,
    StatPoint, State, Stats, Textures, Thing, Tile, ToClient, World,
};

use crate::{
    art::{Art, badge, face},
    backups::Backups,
    data::{Person, Stack},
    filepage,
    filters::Filters,
    game::{Tab, slider_change},
    harms::Harms,
    link::{Layer, Link, News, TileAsk},
    map::{Room, Spot, View, Walker},
    plugins::Plugins,
    shell::{Field, LineKind, Page, Shell, for_rust},
    solid::Deep,
    sound::{self, Sound},
    tiles::{Tiles, zoom_for},
};

const WIDE: i32 = 2_000_000;
/// Beş saniyede bir, üç boyut için yaklaşık üç dakika.
const PATIENCE: u32 = 110;
pub const WORLDS: [World; 3] = [World::Overworld, World::Nether, World::End];
/// Oyunun komutlarındaki kip adları, `data::MODES` sırasıyla.
pub const MODE_WORDS: [&str; 4] = ["survival", "creative", "adventure", "spectator"];
pub const MEMORY: [u32; 2] = [1024, 16384];
pub const NO_STEAM: &str = "Steam'e bağlanılamadı, oyuncular giremeyebilir";

/// Mac'te Rust yalnızca eklenti ve özellik denemek içindir: bir iki kişi, küçük harita.
pub const TRIAL: bool = cfg!(target_os = "macos");
/// Rust haritasının kenarı, metre.
pub const RUST_SIZE: [u32; 2] = if TRIAL { [1000, 2000] } else { [1000, 6000] };
pub const RUST_SLOTS: f32 = if TRIAL { 10.0 } else { 200.0 };
/// Yeni Rust sunucusunda önerilen harita boyu ve kişi sayısı.
pub const RUST_DRAFT: (u32, u32) = if TRIAL { (1000, 2) } else { (3000, 50) };

#[derive(Clone, PartialEq, Debug)]
pub enum Status {
    Connecting,
    Online,
    Trouble(SharedString),
    /// Eski sürümün servisi açık bir sunucuyu yönetiyor; kullanıcının kararı bekleniyor.
    Old,
}

pub enum Wait {
    History,
    Players,
    Inventory(SharedString),
    Map(usize),
    Create,
    Backups,
    Plugins,
    Harms,
    Allowed,
    Versions(Software),
    Game,
    Textures,
    Things,
    Framework,
    RustSettings,
    Staff,
    Deaths,
    Reports,
    /// Yetki yazıldı; liste yeniden okunur.
    StaffSet,
    BagSet,
    Reach,
    MapCheck(MapChoice),
    MapSet,
    ExtraSet,
    StatsPast,
    Deeds,
    Bans,
    Items,
    /// Eşya verilince söylenecek yazı.
    Given(SharedString),
    Boosts,
    BoostSet,
    WipePreview,
    WipeSaved,
    /// Planın listesine eklenecek hazır harita.
    WipeMap(MapChoice),
    /// Eklentinin ayarı yazıldı; dosya yeniden okunur.
    SettingsSaved(String),
    PluginFile,
    Files(String),
    FilesFound(String),
    /// Sessiz: açık dosya diskte değişti mi diye.
    FileRead(String, bool),
    FileSaved,
    FileWork(filepage::Work),
    Trash,
    PluginSettings(String),
    Places(usize),
    Find(String, u32),
    Offer,
    Other,
}

impl Wait {
    /// Dosyalar sekmesinin.
    fn is_file(&self) -> bool {
        matches!(
            self,
            Self::Files(_)
                | Self::FilesFound(_)
                | Self::FileRead(..)
                | Self::FileSaved
                | Self::FileWork(_)
                | Self::Trash
        )
    }
}

pub struct Live {
    pub link: Link,
    pub status: Status,
    /// Sunucu listesi en az bir kez geldi.
    pub known: bool,
    pub servers: Vec<Server>,
    pub current: Option<ServerId>,
    pub stats: Option<Stats>,
    pub maps: [Option<MapInfo>; 3],
    pub tiles: Tiles,
    /// Gezilmemiş yerler: tohumdan hesaplanan, altta duran katman.
    pub seed: Tiles,
    /// Rust: ev kurulamayan yerler.
    pub ban: Tiles,
    pub filters: Filters,
    /// Rust: araçlar, helikopterler, dolaplar.
    pub things: Vec<Thing>,
    /// Rust eklentileri.
    pub mods: crate::carbon::Mods,
    pub rust: Option<RustSettings>,
    pub watch: Option<crate::bring::Watch>,
    /// Uygulamanın içinde açık eklenti sitesi.
    pub web: Option<crate::web::Web>,
    /// Bırakılacak siteler; görünüm arayüzün kilidi dışında kapatılır.
    pub left: Vec<crate::web::Web>,
    pub staff: Vec<Staff>,
    /// Oyunculara yapılanlar, eskiden yeniye.
    pub deeds: Vec<Deed>,
    pub bans: Vec<Ban>,
    pub stats_past: Option<Vec<StatPoint>>,
    pub reach: Option<Reach>,
    /// Eşiği aşılan ölçümler, `AlarmKind` sırasıyla.
    pub alarmed: [bool; 2],
    /// Verilebilecek eşyalar; istenmediyse `None`.
    pub items: Option<Vec<ItemKind>>,
    /// Carbon'la gelen çarpanlar; Carbon yoksa bilinmez.
    pub boosts: Option<Modules>,
    /// Eskiden yeniye.
    pub deaths: Vec<Death>,
    pub reports: Vec<Report>,
    /// Olaylar açılmadan gelen ihbarlar.
    pub fresh_reports: u32,
    /// Tohum haritası için kalan sorma hakkı (üç boyut birlikte).
    patience: u32,
    /// Yapıların en son sorulduğu alan.
    asked_places: [[i32; 4]; 3],
    pub backups: Backups,
    pub plugins: Plugins,
    pub harms: Harms,
    pub allowed: Vec<String>,
    /// Girmek isteyip geri çevrilenler.
    pub knocks: Vec<String>,
    focus: [Option<Spot>; 3],
    /// Haritayı kullanıcı oynattı ya da bir oyuncuya açıldı; artık kendiliğinden kaymaz.
    pub settled: [bool; 3],
    /// Yeni sunucu ekranı açık.
    pub setup: bool,
    pub creating: bool,
    /// Yeni sunucunun ya da ayarların sürgüleri: kişi ve bellek (MB).
    pub draft: (u32, u32),
    /// Kurulacak Rust haritasının kenarı, metre.
    pub draft_size: u32,
    /// Mac'te Rust: Wine'ın inmesine izin verildi.
    pub draft_wine: bool,
    /// Rust: yeni sunucuya yalnız bu bilgisayardan girilsin.
    pub draft_here: bool,
    /// Yeni sunucuya yalnızca izin verilenler girsin.
    pub draft_door: bool,
    pub draft_software: Software,
    /// Boşsa önerilen sürüm.
    pub draft_version: Option<String>,
    pub versions: HashMap<Software, Vec<GameVersion>>,
    /// Ayarlar'da açık sekme.
    pub tab: Tab,
    /// Açık sıfırlama planları sayfası.
    pub wipes: Option<crate::wipes::Desk>,
    pub game: Option<GameSettings>,
    pub game_restart: bool,
    /// Sürüklenen sürgü ve yeri.
    pub game_drag: Option<(usize, f32)>,
    pub deep: Option<Deep>,
    /// Yüzü alınamayanlar ve yeniden sorulacakları tur.
    faceless: Vec<(SharedString, u32)>,
    /// Simge paketinin yeniden sorulacağı an.
    icons_at: Option<u32>,
    /// Ağ yokken seyrekleşir.
    icons_wait: u32,
    pub places: [Vec<Place>; 3],
    pub textures: Option<Textures>,
    /// Kullanıcı düz renklerle kalmak istedi.
    pub no_textures: bool,
    /// Geçilmek istenen sürüm.
    pub upgrade: Option<String>,
    pub waits: HashMap<u64, Wait>,
}

pub fn now_ms() -> u64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.map_or(0, |d| d.as_millis() as u64)
}

fn clock(at_ms: u64) -> SharedString {
    let at = jiff::Timestamp::from_millisecond(at_ms as i64).unwrap_or_default();
    let at = at.to_zoned(jiff::tz::TimeZone::system());
    format!("{:02}.{:02}", at.hour(), at.minute()).into()
}

/// Saniyesiyle saat; kısa olaylarda dakika yetmez.
pub fn exact(at_ms: u64) -> SharedString {
    let at = jiff::Timestamp::from_millisecond(at_ms as i64).unwrap_or_default();
    let at = at.to_zoned(jiff::tz::TimeZone::system());
    format!("{:02}.{:02}.{:02}", at.hour(), at.minute(), at.second()).into()
}

fn dim_of(world: World) -> usize {
    world as usize
}

pub fn seed(name: &str) -> usize {
    name.bytes()
        .fold(7usize, |h, b| (h * 31 + b as usize) % 9973)
}

/// Yirmilik değeri on kalbe çevirir; canı kalan oyuncu boş görünmez.
fn tenth(value: f32) -> usize {
    (value / 2.0).ceil().clamp(0.0, 10.0) as usize
}

pub fn free_port(servers: &[Server], game: Game) -> u16 {
    // Rust sunucusu yanındaki kapıları da kullanır; aralık bırakılır.
    let (first, step) = match game {
        Game::Minecraft => (25565, 1),
        Game::Rust => (28015, 10),
    };
    (first..=u16::MAX)
        .step_by(step)
        .find(|p| servers.iter().all(|s| s.port != *p))
        .unwrap_or(first)
}

/// Minecraft 1.`minor` sürümünden eski mi? 26.x ve bilinmeyen sürüm eski sayılmaz.
pub fn older(version: &str, minor: u32) -> bool {
    let mut parts = version.split('.').map(str::parse::<u32>);
    parts.next() == Some(Ok(1)) && matches!(parts.next(), Some(Ok(v)) if v < minor)
}

impl Live {
    pub fn new() -> Self {
        Self {
            link: Link::open(),
            status: Status::Connecting,
            known: false,
            servers: Vec::new(),
            current: None,
            stats: None,
            maps: [None; 3],
            tiles: Tiles::default(),
            seed: Tiles::distant(),
            ban: Tiles::distant(),
            filters: Filters::default(),
            things: Vec::new(),
            mods: Default::default(),
            rust: None,
            watch: None,
            web: None,
            left: Vec::new(),
            staff: Vec::new(),
            deeds: Vec::new(),
            bans: Vec::new(),
            stats_past: None,
            reach: None,
            alarmed: [false; 2],
            items: None,
            boosts: None,
            deaths: Vec::new(),
            reports: Vec::new(),
            fresh_reports: 0,
            patience: PATIENCE,
            asked_places: [[0; 4]; 3],
            backups: Backups::default(),
            plugins: Plugins::default(),
            harms: Harms::default(),
            allowed: Vec::new(),
            knocks: Vec::new(),
            focus: [None; 3],
            settled: [false; 3],
            setup: false,
            creating: false,
            draft: (20, 4096),
            draft_size: RUST_DRAFT.0,
            draft_wine: false,
            draft_here: TRIAL,
            draft_door: true,
            draft_software: Software::Paper,
            draft_version: None,
            versions: HashMap::new(),
            tab: Tab::Game,
            wipes: None,
            game: None,
            game_restart: false,
            game_drag: None,
            deep: None,
            faceless: Vec::new(),
            icons_at: None,
            icons_wait: 30,
            places: Default::default(),
            textures: None,
            no_textures: false,
            upgrade: None,
            waits: HashMap::new(),
        }
    }

    pub fn server(&self) -> Option<&Server> {
        self.servers
            .iter()
            .find(|s| Some(&s.id) == self.current.as_ref())
    }

    pub fn ask(&mut self, ask: Ask, wait: Wait) {
        let id = self.link.ask(ask);
        self.waits.insert(id, wait);
    }

    /// Seçili sunucuya istek.
    pub fn send(&mut self, ask: impl FnOnce(ServerId) -> Ask) {
        if let Some(server) = self.current.clone() {
            self.ask(ask(server), Wait::Other);
        }
    }

    fn ask_map(&mut self, dim: usize) {
        if self
            .waits
            .values()
            .any(|w| matches!(w, Wait::Map(d) if *d == dim))
        {
            return;
        }
        if let Some(server) = self.current.clone() {
            self.ask(
                Ask::Map {
                    server,
                    world: WORLDS[dim],
                },
                Wait::Map(dim),
            );
        }
    }

    pub fn most(&self, dim: usize) -> u8 {
        self.maps[dim].map_or(0, |m| m.max_zoom)
    }

    pub fn area(&self, dim: usize) -> Option<Room> {
        let map = self.maps[dim]?;
        // Tohum haritası varken dünya sınırsızdır; bu sayı yalnızca hesabı güvende tutar.
        let room = if map.seeded {
            Some([-WIDE, -WIDE, WIDE, WIDE])
        } else {
            map.area
        };
        Some(room?.map(|v| v as f32))
    }

    /// Boyutun bakılacak yeri: ilk oyuncu, yoksa dünyanın başlangıcı.
    pub fn focus(&self, dim: usize) -> Option<Spot> {
        let [x0, z0, x1, z1] = self.area(dim)?;
        let [x, z] = self.maps[dim]?.spawn.unwrap_or_default().map(|v| v as f32);
        let start = || (x.clamp(x0, x1), z.clamp(z0, z1));
        Some(self.focus[dim].unwrap_or_else(start))
    }

    /// Dünyanın gerçekten kayıtlı olan alanı.
    pub fn saved(&self, dim: usize) -> Option<[i32; 4]> {
        self.maps[dim]?.area
    }

    /// Küçük resimlerin karosu.
    pub fn cover(&self, dim: usize) -> Option<Tile> {
        let at = self.focus(dim)?;
        let part = |v: f32| (v / 256.0).floor() as i32;
        Some(Tile {
            zoom: self.most(dim).min(1),
            x: part(at.0),
            z: part(at.1),
        })
    }

    /// Görünen yerin çevresindeki yapılar; bakış yeterince kayınca yeniden sorulur.
    fn ask_places(&mut self, dim: usize, view: &View, area: Spot) {
        const STEP: f32 = 1024.0;
        let (a, b) = (view.spot((0.0, 0.0), area), view.spot(area, area));
        if b.0 - a.0 > 16.0 * STEP {
            return;
        }
        let low = |v: f32| ((v / STEP).floor() * STEP) as i32;
        let high = |v: f32| ((v / STEP).ceil() * STEP) as i32;
        let seen = [low(a.0), low(a.1), high(b.0), high(b.1)];
        if self.asked_places[dim] == seen {
            return;
        }
        let asked = |w: &Wait| matches!(w, Wait::Places(d) if *d == dim);
        if let Some(server) = self
            .current
            .clone()
            .filter(|_| !self.waits.values().any(asked))
        {
            let world = WORLDS[dim];
            self.asked_places[dim] = seen;
            self.ask(
                Ask::Places {
                    server,
                    world,
                    area: seen,
                },
                Wait::Places(dim),
            );
        }
    }

    /// Sunucunun inşaat yasağı haritası var mı?
    pub fn bans_builds(&self) -> bool {
        self.maps[0].is_some_and(|m| m.no_build.is_some())
    }

    fn ask_tiles(&mut self, dim: usize, tiles: Vec<Tile>, layer: Layer) {
        let Some(server) = &self.current else { return };
        for tile in tiles {
            self.link.tile(TileAsk {
                server: server.clone(),
                world: WORLDS[dim],
                tile,
                layer,
            });
        }
    }
}

impl Shell {
    /// Her karede bir kez: gelen haberler, yürüyen oyuncular ve eksik karolar.
    pub fn live_tick(&mut self, frame: u32, cx: &mut Context<Self>) {
        let Some(live) = &self.live else { return };
        let news: Vec<_> = live.link.news.try_iter().take(400).collect();
        // Yürüyenler kendi karelerini ister (`astir`); akışları ekranı baştan çizdirmez.
        let step = |news: &News| {
            let News::Message(message) = news else {
                return false;
            };
            let ToClient::Event { event } = &**message else {
                return false;
            };
            matches!(event, Event::Moves { .. })
        };
        let heard = !news.iter().all(step);
        for news in news {
            self.hear(news);
        }
        self.pace();
        self.deep_people();
        self.web_tick(frame, cx);
        let (area, dim, view) = (self.area, self.dim, self.views[self.dim]);
        // Oyuncular ekranı kimse seçilmemişken en uzun oynayanı gösterir; çantası da sorulsun.
        if self.page == Page::Players && self.selected.is_none_or(|i| self.gone.contains(&i)) {
            self.selected = self.longest();
        }
        let picked = self.selected.filter(|i| !self.gone.contains(i));
        // Rust oyuncusunu SteamID ayırır.
        let picked = picked
            .and_then(|i| self.player_id(i))
            .map(SharedString::from);
        let strolling: Vec<SharedString> = if self.on_rust() && self.deep().is_some() {
            let ids = self.online().filter_map(|i| self.player_id(i));
            ids.map(SharedString::from).collect()
        } else {
            Vec::new()
        };
        if self.wipes_open() && self.wipes_tick() {
            cx.notify();
        }
        let looking = matches!(self.page, Page::Map | Page::Players);
        let shelf = self.page == Page::Backups;
        let plugins = self.page == Page::Plugins;
        let damage = self.page == Page::Damage && !self.on_rust();
        if damage && self.playing {
            // Oynatma bütün olayı yaklaşık sekiz saniyede gösterir.
            self.time = (self.time + 0.004).min(1.0);
            self.playing = self.time < 1.0;
            cx.notify();
        }
        if self
            .live
            .as_ref()
            .is_some_and(|l| l.status == Status::Online)
        {
            if !self.ready() {
                let software = self.live.as_ref().map(|l| l.draft_software);
                software.into_iter().for_each(|s| self.ask_versions(s));
            } else if self.page == Page::Settings {
                self.software()
                    .into_iter()
                    .for_each(|s| self.ask_versions(s));
            }
        }
        if self.page == Page::Players && self.bag_opens() {
            self.want_body();
            self.ask_items();
        }
        let items = self.unseen_items();
        let mapped = self.page == Page::Map;
        let text = self.text(Field::Plugin).to_owned();
        let Some(live) = &mut self.live else { return };
        if live.status == Status::Online && live.current.is_some() {
            let rust = live.server().is_some_and(|s| s.game == Game::Rust);
            let most = live.most(dim);
            let near = live.deep.is_some() || most > 0 && zoom_for(view.scale, most) <= 1;
            if mapped
                && near
                && !rust
                && let Some(server) = live.current.clone()
            {
                live.link.look(&server);
            }
            for dim in 0..if rust { 1 } else { 3 } {
                // Tohum haritası arka planda hazırlanır, haberi gelmez; bir süre arada bir sorulur.
                let seeding = live.maps[dim].is_some_and(|m| !m.seeded) && live.patience > 0;
                if (live.area(dim).is_none() || seeding) && frame.is_multiple_of(150) {
                    live.patience = live.patience.saturating_sub(1);
                    live.ask_map(dim);
                }
                if let Some(tile) = live.cover(dim)
                    && live.tiles.request(dim, tile)
                {
                    live.ask_tiles(dim, vec![tile], Layer::Real);
                }
                if let Some(tile) = live.cover(dim)
                    && live.maps[dim].is_some_and(|m| m.seeded)
                    && live.seed.request(dim, tile)
                {
                    live.ask_tiles(dim, vec![tile], Layer::Seed);
                }
            }
            if live.area(dim).is_some() {
                let wanted = live.tiles.want(dim, &view, area, live.most(dim));
                live.ask_tiles(dim, wanted, Layer::Real);
                if live.maps[dim].is_some_and(|m| m.seeded) {
                    let wanted = live.seed.want(dim, &view, area, live.most(dim));
                    live.ask_tiles(dim, wanted, Layer::Seed);
                }
                if live.filters.ban && live.bans_builds() {
                    let wanted = live.ban.want(dim, &view, area, live.most(dim));
                    live.ask_tiles(dim, wanted, Layer::Ban);
                }
                // Rust sunucusu önemli yerlerini açıldıktan biraz sonra öğrenir, haberi gelmez.
                if rust && live.places[dim].is_empty() && frame.is_multiple_of(300) {
                    live.asked_places[dim] = [0; 4];
                }
                if live.filters.places {
                    live.ask_places(dim, &view, area);
                }
                // Servis yalnızca biri bakarken sorar; sunucuya yük olmasın diye seyrek.
                let open = matches!(live.server().map(|s| &s.state), Some(State::Running { .. }));
                if rust
                    && mapped
                    && live.filters.wants_things()
                    && open
                    && frame.is_multiple_of(300)
                    && !live.waits.values().any(|w| matches!(w, Wait::Things))
                    && let Some(server) = live.current.clone()
                {
                    live.ask(Ask::Things { server }, Wait::Things);
                }
            }
            if let Some(server) = &live.current {
                items
                    .into_iter()
                    .for_each(|name| live.link.item(server.clone(), name));
            }
            let turn = self.turn;
            // Simgeler oyunun kendi dosyasından çıkar (~40 MB). Dokular onaylandıysa zaten inmiştir;
            // yoksa oyuncuların ekranı açılınca iner.
            let agreed = matches!(live.textures, Some(Textures::Ready));
            if (agreed || self.page == Page::Players)
                && live.icons_at.is_some_and(|at| at <= turn)
                && let Some(server) = live.current.clone()
            {
                live.icons_at = None;
                live.link.icons(server);
            }
            let late = live.faceless.extract_if(.., |(_, at)| *at < turn);
            late.for_each(|(name, _)| live.link.face(name));
            if let (true, Some(server)) = (damage, live.current.clone()) {
                // Kayıtlar gecikmeyle yazılır; ekran açıkken arada bir yeniden sorulur.
                if frame.is_multiple_of(300)
                    && !live.waits.values().any(|w| matches!(w, Wait::Harms))
                {
                    live.ask(
                        Ask::Harms {
                            server: server.clone(),
                        },
                        Wait::Harms,
                    );
                }
                for shot in live.harms.unseen() {
                    live.link.harm(server.clone(), shot);
                }
            }
            if let (true, Some(server)) = (plugins, live.current.clone()) {
                if live.plugins.shop
                    && let Some(text) = live.plugins.settle(&text)
                {
                    let ask = Ask::FindPlugins {
                        server,
                        text: text.clone(),
                        skip: 0,
                    };
                    live.ask(ask, Wait::Find(text, 0));
                }
                for project in live.plugins.unseen() {
                    live.link.icon(project);
                }
            }
            if let (true, Some(server)) = (shelf, live.current.clone()) {
                for backup in live.backups.unseen() {
                    live.link.shot(server.clone(), backup);
                }
            }
            let asked = live.waits.values().any(|w| matches!(w, Wait::Inventory(_)));
            // 3B'de herkes giydikleriyle görünür: seçili kimse yoksa sırayla sorulur.
            let turn = (frame / 60) as usize;
            let next = || strolling.get(turn % strolling.len().max(1)).cloned();
            let (name, due) = match picked.filter(|_| looking) {
                Some(name) if strolling.len() < 2 || !turn.is_multiple_of(3) => (Some(name), true),
                _ => (next(), !strolling.is_empty()),
            };
            if let (Some(name), true, false) = (name, due && frame.is_multiple_of(60), asked)
                && let Some(server) = live.current.clone()
            {
                let ask = Ask::Inventory {
                    server,
                    player: name.to_string(),
                };
                live.ask(ask, Wait::Inventory(name));
            }
        }
        let most = live.most(dim);
        live.tiles.freeze(dim, &view, area, most, &live.seed);
        for picture in live
            .tiles
            .take_trash()
            .into_iter()
            .chain(live.seed.take_trash())
            .chain(live.ban.take_trash())
        {
            cx.drop_image(picture, None);
        }
        if heard {
            cx.notify();
        }
    }

    fn hear(&mut self, news: News) {
        let Some(live) = &mut self.live else { return };
        match news {
            News::Online => {
                live.status = Status::Online;
                live.waits.clear();
                live.creating = false;
                live.tiles.forget_asks();
                live.seed.forget_asks();
                live.ban.forget_asks();
                if let Some(deep) = &mut live.deep {
                    deep.forget_asks();
                }
                live.ask(Ask::Servers, Wait::Other);
            }
            News::OldVersion => live.status = Status::Old,
            News::Offline(why) => live.status = Status::Trouble(why.into()),
            News::Tile(ask, got) => {
                if Some(&ask.server) == live.current.as_ref() {
                    let layer = match ask.layer {
                        Layer::Real => &mut live.tiles,
                        Layer::Seed => &mut live.seed,
                        Layer::Ban => &mut live.ban,
                    };
                    layer.arrive(dim_of(ask.world), ask.tile, got);
                }
            }
            News::Solid(server, world, at, far, got) => {
                if let Some(deep) = &mut live.deep {
                    deep.arrive((&server, world), (at, far), got, self.turn);
                }
            }
            News::Drape(server, at, got) => {
                if let Some(deep) = &mut live.deep {
                    deep.drape(&server, at, got, self.turn);
                }
            }
            News::Atlas(server, atlas) => {
                if let Some(deep) = &mut live.deep {
                    match atlas {
                        Some(atlas) => deep.atlas(&server, atlas),
                        None => deep.retry = self.turn + 60,
                    }
                }
            }
            News::Face(name, Some(face)) => {
                let whose = |p: &Person| p.name == name || p.steam.as_deref() == Some(&*name);
                if let Some(i) = self.people.iter().position(whose) {
                    let old = std::mem::replace(&mut self.art.faces[i], face);
                    live.tiles.discard(Some(old));
                }
            }
            // Mojang'a o an ulaşılamamış olabilir; birkaç dakika sonra yeniden sorulur.
            News::Face(name, None) => live.faceless.push((name, self.turn + 5400)),
            News::Skin(name, skin) => {
                let own = skin.clone().filter(|_| self.bodies.contains_key(&name));
                if let Some((pixels, slim)) = own {
                    self.take_body(&name, &pixels, slim);
                }
                let Some(live) = &mut self.live else { return };
                if let Some(deep) = &mut live.deep {
                    deep.skin(name, skin, self.turn);
                }
            }
            News::Item(server, name, picture) => {
                if live.current.as_ref() == Some(&server) {
                    self.art.icons.got(name, picture);
                }
            }
            News::Icons(server, got) => {
                if live.current.as_ref() == Some(&server) {
                    match got {
                        Ok(icons) => live.tiles.discard(self.art.icons.arrived(icons)),
                        Err(()) => self.art.icons.delayed(),
                    }
                    // Hazırlanıyor ya da siteden tamamlanıyor; değilse bir daha sorulmaz.
                    live.icons_at =
                        (self.art.icons.is_coming()).then_some(self.turn + live.icons_wait);
                    live.icons_wait = (live.icons_wait * 2).min(9000);
                }
            }
            News::Harm(server, shot, picture) => {
                if Some(&server) == live.current.as_ref()
                    && let Some(place) = live.harms.shots.get_mut(&shot)
                {
                    *place = picture;
                }
            }
            News::Icon(project, picture) => {
                if let Some(place) = live.plugins.icons.get_mut(&project) {
                    *place = picture;
                }
            }
            News::Shot(server, backup, picture) => {
                if Some(&server) == live.current.as_ref()
                    && let Some(place) = live.backups.shots.get_mut(&backup)
                {
                    *place = picture;
                }
            }
            News::LookPicture(server, logo, picture) => {
                if Some(&server) == live.current.as_ref() {
                    self.previews[usize::from(!logo)].picture = Some(picture);
                }
            }
            News::Message(message) => match *message {
                ToClient::Reply { id, reply } => {
                    let wait = live.waits.remove(&id);
                    match wait {
                        Some(wait) if wait.is_file() => self.file_answered(wait, reply),
                        wait => self.answered(wait, reply),
                    }
                }
                ToClient::Failed { id, message } => {
                    let wait = live.waits.remove(&id);
                    live.creating &= !matches!(wait, Some(Wait::Create));
                    if matches!(wait, Some(Wait::Find(..))) {
                        live.plugins.looking = false;
                    }
                    if matches!(wait, Some(Wait::Harms)) {
                        let reason = message.clone();
                        self.take_harms(Recorder::Broken { reason }, Vec::new());
                        return;
                    }
                    if let Some(wait) = wait.as_ref().filter(|w| w.is_file()) {
                        if self.file_failed(wait) {
                            sound::play(Sound::Fail);
                            self.tell(message);
                        }
                        return;
                    }
                    if matches!(wait, Some(Wait::WipePreview)) {
                        self.wipe_seen(Err(message));
                        return;
                    }
                    if matches!(wait, Some(Wait::WipeMap(_))) {
                        sound::play(Sound::Fail);
                        self.tell(message);
                        return;
                    }
                    if let Some(Wait::MapCheck(map)) = wait {
                        self.map_checked(map, Err(message.into()));
                        return;
                    }
                    if matches!(wait, Some(Wait::ExtraSet)) {
                        sound::play(Sound::Fail);
                        self.extra_wrong = Some(message.into());
                        return;
                    }
                    if matches!(wait, Some(Wait::MapSet)) {
                        self.map_set(false);
                        self.tell(message);
                        return;
                    }
                    if matches!(wait, Some(Wait::PluginFile)) {
                        live.mods.path = None;
                    }
                    if matches!(wait, Some(Wait::StatsPast)) {
                        live.stats_past = Some(Vec::new());
                    }
                    if matches!(wait, Some(Wait::Items)) {
                        live.items = Some(Vec::new());
                    }
                    // Yazılamayan ayarın gerçek hâli gösterilsin.
                    if matches!(wait, Some(Wait::BoostSet)) {
                        self.tell(message);
                        self.ask_boosts();
                        return;
                    }
                    if let Some(Wait::SettingsSaved(file)) = wait {
                        self.tell(message);
                        self.open_settings(file);
                        return;
                    }
                    if let Some(Wait::Versions(software)) = wait {
                        // Boş liste "alınamadı" demek; kullanıcı isteyince yeniden sorulur.
                        live.versions.insert(software, Vec::new());
                    }
                    if matches!(wait, Some(Wait::Offer)) {
                        live.plugins.wanted = None;
                    }
                    // Arka plan soruları kullanıcıyı ilgilendirmez.
                    if matches!(
                        wait,
                        Some(
                            Wait::Create
                                | Wait::Find(..)
                                | Wait::Offer
                                | Wait::PluginFile
                                | Wait::PluginSettings(_)
                                | Wait::StaffSet
                                | Wait::BagSet
                                | Wait::Given(_)
                                | Wait::Other
                        )
                    ) {
                        sound::play(Sound::Fail);
                        self.tell(message);
                    }
                }
                ToClient::Event { event } => self.happened(event),
            },
        }
    }

    fn answered(&mut self, wait: Option<Wait>, reply: Reply) {
        let Some(live) = &mut self.live else { return };
        match (reply, wait) {
            (Reply::Servers { servers }, _) => {
                live.servers = servers;
                live.known = true;
                let old = live.current.take();
                let still = old.filter(|id| live.servers.iter().any(|s| s.id == *id));
                if let Some(id) = still.or_else(|| live.servers.first().map(|s| s.id.clone())) {
                    self.open_server(id);
                }
            }
            (Reply::Created { server }, _) => {
                live.creating = false;
                live.setup = false;
                let id = server.id.clone();
                self.put_server(server);
                self.open_server(id);
            }
            (Reply::History { lines }, Some(Wait::History)) => {
                self.log.clear();
                self.chat.clear();
                lines
                    .into_iter()
                    .for_each(|line| self.hear_line(line, false));
            }
            (Reply::Players { players }, Some(Wait::Players)) => self.seat(players),
            (Reply::Inventory { items }, Some(Wait::Inventory(name))) => {
                let whose = |p: &&mut Person| p.name == name || p.steam.as_deref() == Some(&*name);
                if let Some(person) = self.people.iter_mut().find(whose) {
                    fill_bags(person, items);
                }
            }
            (Reply::Plugins { plugins, restart }, Some(Wait::Plugins)) => {
                live.plugins.fill(plugins, restart)
            }
            (Reply::Versions { versions }, Some(Wait::Versions(software))) => {
                live.versions.insert(software, versions);
            }
            (Reply::GameSettings { settings, restart }, Some(Wait::Game)) => {
                live.game = Some(settings);
                live.game_restart = restart;
            }
            (Reply::Places { places }, Some(Wait::Places(dim))) => live.places[dim] = places,
            (Reply::Things { things }, Some(Wait::Things)) => live.things = things,
            (Reply::Staff { staff }, Some(Wait::Staff)) => live.staff = staff,
            (Reply::Deaths { deaths }, Some(Wait::Deaths)) => live.deaths = deaths,
            (Reply::Reports { reports }, Some(Wait::Reports)) => live.reports = reports,
            (Reply::Done, Some(Wait::StaffSet)) => self.ask_staff(),
            (Reply::Deeds { deeds }, Some(Wait::Deeds)) => {
                live.deeds = deeds;
                self.name_gifts();
            }
            (Reply::Bans { bans }, Some(Wait::Bans)) => live.bans = bans,
            (Reply::Reach { reach }, Some(Wait::Reach)) => live.reach = Some(reach),
            (Reply::MapCheck { check }, Some(Wait::WipeMap(map))) => {
                self.wipe_map_ready(map, &check);
            }
            (Reply::MapCheck { check }, Some(Wait::MapCheck(map))) => {
                self.map_checked(map, Ok(check));
            }
            (Reply::Done, Some(Wait::MapSet)) => self.map_set(true),
            (Reply::Done, Some(Wait::ExtraSet)) => {
                self.extra_wrong = None;
                self.tell("Kaydedildi, sonraki açılışta geçerli olur");
            }
            (Reply::StatsPast { points }, Some(Wait::StatsPast)) => live.stats_past = Some(points),
            (Reply::Items { items }, Some(Wait::Items)) => live.items = Some(items),
            (Reply::Done, Some(Wait::Given(told))) => self.tell(told),
            (Reply::WipePreview { preview }, Some(Wait::WipePreview)) => {
                self.wipe_seen(Ok(preview));
            }
            (Reply::Done, Some(Wait::WipeSaved)) => self.wipe_saved(),
            (Reply::Modules { modules }, Some(Wait::Boosts)) => live.boosts = Some(modules),
            (Reply::Done, Some(Wait::BoostSet)) => {
                if !live.waits.values().any(|w| matches!(w, Wait::BoostSet)) {
                    self.ask_boosts();
                }
            }
            (Reply::Done, Some(Wait::SettingsSaved(file))) => self.open_settings(file),
            (Reply::RustSettings { settings, restart }, Some(Wait::RustSettings)) => {
                live.game_restart = restart;
                self.take_rust(settings);
            }
            (
                Reply::Framework {
                    frameworks,
                    plugins,
                    only_carbon,
                },
                Some(Wait::Framework),
            ) => {
                live.mods.frameworks = Some(frameworks);
                (live.mods.count, live.mods.only_carbon) = (plugins, only_carbon);
                self.ask_boosts();
            }
            (reply @ Reply::PluginFile { .. }, Some(Wait::PluginFile)) => {
                let name = match &reply {
                    Reply::PluginFile { plugin, .. } => plugin.name.clone(),
                    _ => String::new(),
                };
                live.mods.offered(reply);
                // Tarayıcıdan dönünce başka bir sayfa açık olabilir.
                if self.page != Page::Plugins {
                    let page = self.addons();
                    self.tell(format!("{name} indi, {page} sayfasında onayını bekliyor"));
                }
            }
            (Reply::PluginSettings { text, stamp }, Some(Wait::PluginSettings(file))) => {
                live.mods.opened(file, &text, stamp);
            }
            (Reply::Textures { textures }, Some(Wait::Textures)) => live.textures = Some(textures),
            (Reply::Allowed { names }, Some(Wait::Allowed)) => live.allowed = names,
            (Reply::Harms { recorder, harms }, Some(Wait::Harms)) => {
                self.take_harms(recorder, harms)
            }
            (Reply::FoundPlugins { found, total }, Some(Wait::Find(text, skip))) => {
                live.plugins.arrive(&text, skip, found, total);
            }
            (Reply::PluginOffer { offer }, Some(Wait::Offer)) => live.plugins.offer = Some(offer),
            (Reply::Backups { backups, plan }, Some(Wait::Backups)) => {
                let old = live.backups.fill(backups, plan);
                live.tiles.discard(old);
            }
            (Reply::Map { map }, Some(Wait::Map(dim))) => {
                let first = live.area(dim).is_none();
                live.maps[dim] = Some(map);
                // Dünya büyümüş olabilir: yapılar da yenilensin.
                live.asked_places[dim] = [0; 4];
                let (Some(room), Some(at)) = (live.area(dim), live.focus(dim)) else {
                    return;
                };
                self.views[dim].room = room;
                if first {
                    self.views[dim] = opening(room, at);
                }
                // Rust adası bir bakışta görünsün; karolar metrede 4 noktadır.
                let size = live.server().and_then(|s| s.world_size);
                if let Some(size) = size {
                    let view = &mut self.views[dim];
                    view.near = 7.0;
                    if first {
                        view.center = (0.0, 0.0);
                        view.scale = self.area.0.min(self.area.1) / (size as f32 * 1.08);
                    }
                }
            }
            _ => {}
        }
    }

    /// Gerçek oyuncuları yollarının şu anki yerine getirir; izlenen haritanın ortasında kalır.
    pub fn pace(&mut self) {
        let now = Instant::now();
        for (person, walker) in self.people.iter_mut().zip(&mut self.walkers) {
            if person.placed {
                person.height = walker.follow(&person.track, now);
            }
        }
        self.keep_up();
    }

    /// Ekranda kıpırdayan bir oyuncu var mı? 3B görünüm kendi karelerini ayrıca sayar.
    pub fn astir(&self) -> bool {
        let view = self.view();
        let seen = |at: Spot| {
            let (x, y) = view.place(at, self.area);
            (-80.0..self.area.0 + 80.0).contains(&x) && (-80.0..self.area.1 + 80.0).contains(&y)
        };
        self.page == Page::Map
            && self.deep().is_none_or(|d| d.picture.is_none())
            && self.here().into_iter().any(|i| {
                let walker = &self.walkers[i];
                walker.moving && seen(walker.at)
            })
    }

    fn moved(&mut self, moves: Vec<Move>) {
        let now = Instant::now();
        let mut left: Vec<usize> = self.online().collect();
        for step in moves {
            // Listede olmayan daha girmemiş ya da çıkmıştır; onu oyuncu listesi getirir.
            let Some(i) = (left.iter()).position(|i| self.people[*i].name == step.player) else {
                continue;
            };
            let i = left.swap_remove(i);
            if self.people[i].stand(&step.at, step.yaw, true, now) {
                self.walkers[i] = Walker::new((step.at.x as f32, step.at.z as f32));
            }
        }
        for i in left {
            self.people[i].track.stay(now);
        }
    }

    fn happened(&mut self, event: Event) {
        let Some(live) = &mut self.live else { return };
        let mine = |id: &ServerId| Some(id) == live.current.as_ref();
        match event {
            Event::Server { server } => {
                // Açılışta mod listesi kesinleşir; elle konmuş mod da görülür.
                let running = |s: &State| matches!(s, State::Running { .. });
                if mine(&server.id)
                    && server.game == Game::Minecraft
                    && running(&server.state)
                    && !live.server().is_some_and(|s| running(&s.state))
                {
                    (live.icons_at, live.icons_wait) = (Some(self.turn), 30);
                }
                let stopped = !matches!(server.state, State::Running { .. });
                if mine(&server.id) && stopped {
                    live.stats = None;
                    live.things.clear();
                    self.seat(Vec::new());
                }
                self.put_server(server);
            }
            Event::Deleted { server } => {
                live.servers.retain(|s| s.id != server);
                if live.current.as_ref() == Some(&server) {
                    live.current = None;
                    let next = live.servers.first().map(|s| s.id.clone());
                    self.page = Page::Map;
                    match next {
                        Some(id) => self.open_server(id),
                        None => {
                            self.files.clear();
                            self.wipe();
                        }
                    }
                }
            }
            Event::Plugins {
                server,
                plugins,
                restart,
            } if mine(&server) => {
                live.plugins.fill(plugins, restart);
                if live.server().is_some_and(|s| s.game == Game::Minecraft) {
                    (live.icons_at, live.icons_wait) = (Some(self.turn), 30);
                }
            }
            // Arada yeni bir değişiklik yollandıysa eski sayı ekrana dönmesin.
            Event::Modules { server, modules }
                if mine(&server) && !live.waits.values().any(|w| matches!(w, Wait::BoostSet)) =>
            {
                live.boosts = Some(modules);
            }
            Event::Inventory {
                server,
                player,
                items,
            } if mine(&server) => {
                let whose = |p: &&mut Person| p.name == player || p.steam.as_ref() == Some(&player);
                if let Some(person) = self.people.iter_mut().find(whose) {
                    fill_bags(person, items);
                }
            }
            Event::Reach { server, reach } if mine(&server) => live.reach = Some(reach),
            Event::Alarm {
                server,
                kind,
                on,
                value,
            } if mine(&server) => self.take_alarm(kind, on, value),
            Event::Deed { server, deed } if mine(&server) => self.take_deed(deed),
            Event::Death { server, death } if mine(&server) => self.take_death(death),
            Event::Report { server, report } if mine(&server) => self.take_report(report),
            Event::RustSettings {
                server,
                settings,
                restart,
            } if mine(&server) => {
                live.game_restart = restart;
                self.take_rust(settings);
            }
            Event::GameSettings {
                server,
                settings,
                restart,
            } if mine(&server) => {
                live.game = Some(settings);
                live.game_restart = restart;
            }
            Event::Textures { server, textures } if mine(&server) => {
                let ready = textures == Textures::Ready;
                live.textures = Some(textures);
                if ready {
                    // Tohum katmanı da yeni dokularla çizilir.
                    live.seed.clear();
                    if let Some(deep) = &mut live.deep {
                        deep.new_textures();
                        live.link.atlas(server);
                    }
                    (0..3).for_each(|dim| live.ask_map(dim));
                }
            }
            Event::Allowed { server, names } if mine(&server) => live.allowed = names,
            Event::Knock { server, name } if mine(&server) => {
                if !live.knocks.contains(&name) {
                    live.knocks.push(name);
                    sound::play(Sound::Knock);
                }
            }
            Event::Harms {
                server,
                recorder,
                harms,
            } if mine(&server) => {
                self.take_harms(recorder, harms);
            }
            Event::HarmWork {
                server,
                work,
                error,
            } if mine(&server) => {
                live.harms.work = work;
                if let Some(error) = error {
                    self.tell(error);
                }
            }
            Event::PluginWork {
                server,
                work,
                error,
            } if mine(&server) => {
                let done = work.is_none();
                live.plugins.work = work;
                if let Some(error) = error {
                    self.tell(error);
                }
                // Kurulan ya da kaldırılan çatının son hâli.
                if done && self.on_rust() {
                    self.next_in_package();
                    self.ask_mods();
                }
            }
            Event::Backups {
                server,
                backups,
                plan,
            } if mine(&server) => {
                let old = live.backups.fill(backups, plan);
                live.tiles.discard(old);
            }
            Event::BackupWork {
                server,
                work,
                error,
            } if mine(&server) => {
                let returned = live.backups.progress(work, error.is_some());
                if let Some(error) = error {
                    self.tell(error);
                } else if returned {
                    self.tell("Dünya o hâline döndü");
                }
            }
            Event::Line { server, line } if mine(&server) => self.hear_line(line, true),
            Event::Players { server, players } if mine(&server) => self.seat(players),
            Event::Moves { server, moves } if mine(&server) => self.moved(moves),
            Event::Stats { server, stats } if mine(&server) => live.stats = Some(stats),
            Event::Tiles {
                server,
                world,
                tiles,
            } if mine(&server) => {
                let dim = dim_of(world);
                if let Some(deep) = &mut live.deep {
                    deep.stale(world, &tiles);
                }
                tiles
                    .into_iter()
                    .for_each(|tile| live.tiles.stale(dim, tile));
                live.ask_map(dim);
            }
            _ => {}
        }
    }

    fn put_server(&mut self, server: Server) {
        let Some(live) = &mut self.live else { return };
        match live.servers.iter_mut().find(|s| s.id == server.id) {
            Some(old) => {
                let on = |s: &Server| matches!(s.state, State::Running { .. });
                let opened = !on(old) && on(&server) && live.current.as_ref() == Some(&server.id);
                let id = server.id.clone();
                let lost = old.steam != Some(false)
                    && server.steam == Some(false)
                    && live.current.as_ref() == Some(&id);
                let turned =
                    std::mem::discriminant(&old.state) != std::mem::discriminant(&server.state);
                // Sıfırlama ölüm listesini siler; sunucu o sırada kapanıp açılır.
                let again =
                    turned && server.game == Game::Rust && live.current.as_ref() == Some(&id);
                // Yeni dünyanın yerleri başkadır; harita çizilene dek eskileri durmasın.
                let land = |s: &Server| (s.seed.clone(), s.world_size, s.map.clone());
                if live.current.as_ref() == Some(&id) && land(old) != land(&server) {
                    live.places = Default::default();
                    live.asked_places = [[0; 4]; 3];
                    self.map_draft = crate::options::MapDraft::of(&server);
                }
                if live.current.as_ref() == Some(&id) && old.extra != server.extra {
                    self.texts[Field::Extra as usize].clone_from(&server.extra);
                }
                *old = server;
                // Kapalıyken bilinmeyen oyun ayarları artık okunabilir.
                if opened {
                    sound::play(Sound::Ready);
                    if live.server().is_some_and(|s| s.game == Game::Minecraft) {
                        live.ask(Ask::GameSettings { server: id }, Wait::Game);
                    }
                }
                if again {
                    self.ask_incidents();
                }
                // Haritada şerit durur; öteki sayfalarda da duyulsun.
                if lost {
                    sound::play(Sound::Fail);
                    if self.page != Page::Map {
                        self.tell(NO_STEAM);
                    }
                }
            }
            None => live.servers.push(server),
        }
    }

    /// Önceki sunucudan kalan her şeyi temizler.
    fn wipe(&mut self) {
        self.people.clear();
        self.walkers.clear();
        self.speech.clear();
        self.art.faces.clear();
        self.gone.clear();
        self.log.clear();
        self.chat.clear();
        self.selected = None;
        self.power = None;
        self.pulse = None;
        self.desk = None;
        self.carry = None;
        self.aim = None;
        self.vital = None;
        self.bodies.clear();
        self.follow = false;
        self.unread = 0;
        self.dim = 0;
        if let Some(live) = &mut self.live {
            live.tiles.clear();
            live.seed.clear();
            live.ban.clear();
            live.things.clear();
            live.mods = Default::default();
            live.rust = None;
            live.watch = None;
            live.left.extend(live.web.take());
            live.staff.clear();
            live.deeds.clear();
            live.bans.clear();
            live.stats_past = None;
            live.wipes = None;
            live.reach = None;
            live.alarmed = [false; 2];
            live.items = None;
            live.boosts = None;
            live.deaths.clear();
            live.reports.clear();
            live.fresh_reports = 0;
            live.patience = PATIENCE;
            live.asked_places = [[0; 4]; 3];
            let shots = std::mem::take(&mut live.backups).shots;
            live.tiles.discard(shots.into_values().flatten());
            let shots = std::mem::take(&mut live.harms).shots;
            live.tiles.discard(shots.into_values().flatten());
            live.allowed.clear();
            live.game = None;
            live.game_restart = false;
            live.game_drag = None;
            live.upgrade = None;
            live.textures = None;
            live.faceless.clear();
            live.places = Default::default();
            if let Some(deep) = live.deep.take() {
                live.tiles.discard(deep.picture);
            }
            live.knocks.clear();
            let icons = std::mem::take(&mut live.plugins).icons;
            live.tiles.discard(icons.into_values().flatten());
            live.maps = [None; 3];
            live.focus = [None; 3];
            live.settled = [false; 3];
            live.stats = None;
            live.waits
                .retain(|_, w| matches!(w, Wait::Create | Wait::Other));
        }
    }

    pub fn open_server(&mut self, id: ServerId) {
        if !self.may_switch(&id) {
            return;
        }
        self.files.serve(&id);
        self.wipe();
        self.picker = false;
        self.erasing = false;
        self.refreshing = false;
        self.wipe_draft = Default::default();
        self.map_draft = Default::default();
        self.previews = Default::default();
        self.extra_wrong = None;
        let Some(live) = &mut self.live else { return };
        live.current = Some(id.clone());
        live.setup = false;
        if let Some(server) = live.server() {
            let draft = (server.slots, server.memory_mb);
            self.map_draft = crate::options::MapDraft::of(server);
            self.texts[Field::Extra as usize].clone_from(&server.extra);
            live.draft = draft;
        }
        live.ask(
            Ask::History {
                server: id.clone(),
                limit: 200,
            },
            Wait::History,
        );
        live.ask(Ask::Players { server: id }, Wait::Players);
        let rust = live.server().is_some_and(|s| s.game == Game::Rust);
        live.tiles.sea = rust;
        live.tiles.discard(self.art.icons.wait(true));
        (live.icons_at, live.icons_wait) = (Some(self.turn), 30);
        if let Some(server) = live.current.clone() {
            live.ask(Ask::Backups { server }, Wait::Backups);
        }
        if let Some(server) = live.current.clone().filter(|_| !rust) {
            live.ask(
                Ask::Plugins {
                    server: server.clone(),
                },
                Wait::Plugins,
            );
            live.ask(
                Ask::Allowed {
                    server: server.clone(),
                },
                Wait::Allowed,
            );
            live.ask(
                Ask::Harms {
                    server: server.clone(),
                },
                Wait::Harms,
            );
            live.ask(
                Ask::GameSettings {
                    server: server.clone(),
                },
                Wait::Game,
            );
            live.ask(Ask::Textures { server }, Wait::Textures);
        }
        (0..if rust { 1 } else { 3 }).for_each(|dim| live.ask_map(dim));
        self.ask_staff();
        self.ask_reach();
        if rust {
            self.dim = 0;
            self.ask_mods();
            self.ask_rust();
            self.ask_incidents();
            if !for_rust(self.page) {
                self.page = Page::Map;
            }
        }
    }

    pub fn create_server(&mut self) {
        // Apple'ın onaylamadığı bir program kullanıcının bilgisi dışında inmesin.
        if TRIAL
            && self
                .live
                .as_ref()
                .is_some_and(|l| l.draft_software == Software::Facepunch && !l.draft_wine)
        {
            self.tell("Önce Wine'ın inmesine izin ver");
            return;
        }
        let name = self.take_text(Field::Name);
        let seed = self.take_text(Field::Seed).trim().to_owned();
        let Some(live) = &mut self.live else { return };
        if live.creating {
            return;
        }
        live.creating = true;
        let name = if name.trim().is_empty() {
            let rust = live.draft_software == Software::Facepunch;
            if rust { "Rust sunucum" } else { "Köy SMP" }.into()
        } else {
            name.trim().to_owned()
        };
        let game = match live.draft_software {
            Software::Facepunch => Game::Rust,
            _ => Game::Minecraft,
        };
        let server = NewServer {
            name,
            game,
            software: live.draft_software,
            version: live.draft_version.clone(),
            port: free_port(&live.servers, game),
            slots: live.draft.0,
            memory_mb: live.draft.1,
            // Rust'ın kendi izin listesi yok; o eklenti ister.
            invite_only: live.draft_door && game == Game::Minecraft,
            seed: Some(seed).filter(|s| !s.is_empty()),
            world_size: (game == Game::Rust).then_some(live.draft_size),
            only_here: live.draft_here && game == Game::Rust,
        };
        live.ask(Ask::Create { server }, Wait::Create);
    }

    fn take_harms(&mut self, recorder: Recorder, harms: Vec<Harm>) {
        // Yüzleri çizilebilsin diye adı geçenler tanınır.
        let people = harms
            .iter()
            .flat_map(|h| &h.culprits)
            .filter(|c| c.cause == Cause::Player);
        let names: Vec<String> = people.map(|c| c.name.clone()).collect();
        for name in names {
            self.find_person(&name);
        }
        let Some(live) = &mut self.live else { return };
        let old = live.harms.fill(recorder, harms);
        live.tiles.discard(old);
    }

    /// Ekranda görünecek ama simgesi hiç istenmemiş eşyalar. İstenmiş sayılırlar.
    fn unseen_items(&mut self) -> Vec<SharedString> {
        let person = self
            .selected
            .filter(|_| matches!(self.page, Page::Map | Page::Players));
        let person = person.map(|i| &self.people[i]);
        let mut names: Vec<SharedString> = person
            .into_iter()
            .flat_map(|p| {
                p.hotbar
                    .iter()
                    .chain(&p.bag)
                    .chain(&p.armour)
                    .chain([&p.left])
            })
            .flatten()
            .map(|stack| stack.key.clone())
            .collect();
        if self.page == Page::Damage
            && let Some(harm) = self.live.as_ref().and_then(|l| l.harms.chosen())
        {
            names.extend(
                harm.lost
                    .iter()
                    .take(5)
                    .map(|g| Stack::from_id(&g.id, 1).key),
            );
        }
        names.extend(self.gift_keys());
        self.art.icons.unasked(names)
    }

    pub fn want_offer(&mut self, project: String) {
        let Some(live) = &mut self.live else { return };
        let Some(server) = live.current.clone() else {
            return;
        };
        live.plugins.wanted = Some(project.clone());
        live.plugins.offer = None;
        live.ask(Ask::PluginOffer { server, project }, Wait::Offer);
    }

    pub fn find_more(&mut self) {
        let Some(live) = &mut self.live else { return };
        let (Some(server), Some(text)) = (live.current.clone(), live.plugins.asked.clone()) else {
            return;
        };
        let skip = live.plugins.found.len() as u32;
        live.plugins.looking = true;
        live.ask(
            Ask::FindPlugins {
                server,
                text: text.clone(),
                skip,
            },
            Wait::Find(text, skip),
        );
    }

    /// Seçili sunucuya istek; örnek gezilirken etkisizdir.
    pub fn order(&mut self, ask: impl FnOnce(ServerId) -> Ask) {
        if let Some(live) = &mut self.live {
            live.send(ask);
        }
    }

    /// Bu türün sürümlerini bir kez sorar.
    pub fn ask_versions(&mut self, software: Software) {
        let Some(live) = &mut self.live else { return };
        let asked = |w: &Wait| matches!(w, Wait::Versions(s) if *s == software);
        if !live.versions.contains_key(&software) && !live.waits.values().any(asked) {
            live.ask(Ask::Versions { software }, Wait::Versions(software));
        }
    }

    /// Kurulacak sunucunun oyunu.
    pub fn pick_game(&mut self, game: Game) {
        let Some(live) = &mut self.live else { return };
        let rust = live.draft_software == Software::Facepunch;
        if rust == (game == Game::Rust) {
            return;
        }
        live.draft.0 = if rust { 20 } else { RUST_DRAFT.1 };
        self.pick_software(if rust {
            Software::Paper
        } else {
            Software::Facepunch
        });
    }

    /// Bakılan sunucu Rust oyununun mu?
    pub fn on_rust(&self) -> bool {
        let server = self.live.as_ref().and_then(|l| l.server());
        server.is_some_and(|s| s.game == Game::Rust)
    }

    pub fn pick_software(&mut self, software: Software) {
        if let Some(live) = &mut self.live {
            live.draft_software = software;
            live.draft_version = None;
        }
        if software == Software::Facepunch {
            return;
        }
        self.ask_versions(software);
    }

    /// Bırakılan sürgünün değerini yollar.
    pub fn drop_slider(&mut self) {
        let drag = self.live.as_mut().and_then(|l| l.game_drag.take());
        let Some((i, part)) = drag else { return };
        let change = slider_change(i, part);
        // Yanıt gelene kadar sürgü eski yerine zıplamasın.
        if let Some(game) = self.live.as_mut().and_then(|l| l.game.as_mut()) {
            game.view_distance = change.view_distance.or(game.view_distance);
            game.growth = change.growth.or(game.growth);
            game.sleepers = change.sleepers.or(game.sleepers);
        }
        self.set_game(change);
    }

    pub fn save_draft(&mut self) {
        let Some(live) = &mut self.live else { return };
        let change = Change {
            slots: Some(live.draft.0),
            memory_mb: Some(live.draft.1),
            ..Change::default()
        };
        live.send(|server| Ask::Configure { server, change });
        self.tell("Kaydedildi, sonraki açılışta geçerli olur");
    }

    /// Gelen listeyle eşitler. Çıkanın yeri korunur ki seçimler kaymasın.
    fn seat(&mut self, players: Vec<Player>) {
        let (rust, now) = (self.on_rust(), Instant::now());
        let mut here = Vec::new();
        let setting = self
            .live
            .as_ref()
            .is_some_and(|l| crate::players::is_setting(&l.waits));
        for player in players {
            let i = self.find_player(&player, rust);
            here.push(i);
            let back = self.gone.contains(&i);
            self.gone.retain(|g| *g != i);
            let person = &mut self.people[i];
            // Yeni gelenin yolu çıktığı yerden sürmez.
            person.placed &= !back;
            person.minutes = (now_ms().saturating_sub(player.joined_ms) / 60_000) as u32;
            // Rust'ta can 100 üzerindendir.
            let full = if rust { 5.0 } else { 1.0 };
            person.hearts = player.health.map(|h| tenth(h / full));
            person.ping = player.ping;
            let meal = if rust { 25.0 } else { 1.0 };
            person.food = player.food.map(|f| tenth(f as f32 / meal));
            // Az önce değiştirilen değerin eskisi araya girmesin.
            if !setting {
                (person.health, person.kcal, person.water) =
                    (player.health, player.food, player.water);
            }
            person.level = player.level;
            person.progress = player.progress.unwrap_or(0.0);
            person.mode = player.mode.map(|m| match m {
                GameMode::Survival => 0,
                GameMode::Creative => 1,
                GameMode::Adventure => 2,
                GameMode::Spectator => 3,
            });
            let Some(at) = player.position else {
                person.placed &= person.track.is_live(now);
                continue;
            };
            let (dim, spot) = (dim_of(at.world), (at.x as f32, at.z as f32));
            if person.stand(&at, player.yaw, false, now) {
                self.walkers[i] = Walker::new(spot);
            }
            if let Some(live) = &mut self.live {
                live.focus[dim].get_or_insert(spot);
                if !std::mem::replace(&mut live.settled[dim], true) {
                    self.views[dim].center = spot;
                }
            }
        }
        for i in 0..self.people.len() {
            if !here.contains(&i) && !self.gone.contains(&i) {
                self.gone.push(i);
            }
        }
    }

    /// Rust'ta iki kişinin adı aynı olabilir ve ad değişebilir; kişiyi SteamID ayırır.
    fn find_player(&mut self, player: &Player, rust: bool) -> usize {
        let Some(id) = player.uuid.as_ref().filter(|_| rust) else {
            return self.find_person(&player.name);
        };
        let known = |p: &Person| p.steam.as_ref() == Some(id);
        let i = self.people.iter().position(known).unwrap_or_else(|| {
            let free = |p: &Person| p.name == player.name && p.steam.is_none();
            let i = self.people.iter().position(free);
            i.unwrap_or_else(|| self.add_person(&player.name))
        });
        if self.people[i].steam.is_none()
            && let Some(live) = &self.live
        {
            // Steam'deki profil resmi.
            live.link.face(id.clone().into());
        }
        self.people[i].steam = Some(id.clone());
        self.people[i].name = player.name.clone().into();
        i
    }

    fn find_person(&mut self, name: &str) -> usize {
        if let Some(i) = self.people.iter().position(|p| p.name == name) {
            return i;
        }
        self.add_person(name)
    }

    fn add_person(&mut self, name: &str) -> usize {
        let rust = self.on_rust();
        let i = self.people.len();
        self.people.push(Person::stranger(name));
        self.walkers.push(Walker::new((0.0, 0.0)));
        self.speech.push(None);
        let look = if rust { badge } else { face };
        self.art.faces.push(look(seed(name)));
        // Minecraft yüzü yalnızca Minecraft oyuncusunun olur.
        if let Some(live) = self.live.as_mut().filter(|_| !rust) {
            live.link.face(name.to_owned().into());
        }
        self.gone.push(i);
        i
    }

    fn hear_line(&mut self, line: Line, fresh: bool) {
        let kind = match line.kind {
            Kind::Info => LineKind::Info,
            Kind::Warn | Kind::Error => LineKind::Warn,
            Kind::Chat => LineKind::Chat,
            Kind::Command => LineKind::Command,
        };
        let mut shown = line.text.clone();
        if kind == LineKind::Chat {
            shown = format!("{}: {}", line.who.as_deref().unwrap_or("Sunucu"), line.text);
            let who = line.who.as_deref().map(|name| self.find_person(name));
            let text: SharedString = line.text.into();
            if let (Some(i), true) = (who, fresh) {
                self.speech[i] = Some((text.clone(), self.clock + 9));
            }
            self.chat.push_back((who, text));
            if self.chat.len() > 60 {
                self.chat.pop_front();
            }
            if fresh && self.page != Page::Chat {
                self.unread = (self.unread + 1).min(99);
            }
        }
        self.log.push_back((clock(line.at_ms), shown.into(), kind));
        if self.log.len() > 300 {
            self.log.pop_front();
        }
    }

    pub fn go_live(&mut self) {
        self.files.clear();
        self.wipe();
        self.art = Art::new(0);
        self.live = Some(Live::new());
        self.page = Page::Map;
    }
}

pub fn opening(room: Room, center: Spot) -> View {
    View {
        center,
        scale: 6.0,
        room,
        loose: true,
        near: 40.0,
    }
}

fn fill_bags(person: &mut Person, items: Vec<Item>) {
    person.searched = true;
    if person.steam.is_some() {
        let stack = |item: Item| (item.slot, Stack::from_id(&item.id, item.count));
        person.pack = items.into_iter().map(stack).collect();
        return;
    }
    person.hotbar = Default::default();
    person.bag = vec![None; 27];
    person.armour = Default::default();
    person.left = None;
    for item in items {
        let stack = Some(Stack::from_id(&item.id, item.count));
        match item.slot {
            at @ 0..=8 => person.hotbar[at as usize] = stack,
            at @ 9..=35 => person.bag[at as usize - 9] = stack,
            // Oyunda ayaktan başa sayılır, ekranda baştan ayağa durur.
            at @ 100..=103 => person.armour[103 - at as usize] = stack,
            -106 => person.left = stack,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worlds_match_their_place_on_screen() {
        for (i, world) in WORLDS.into_iter().enumerate() {
            assert_eq!(dim_of(world), i);
        }
    }

    #[test]
    fn a_hurt_player_never_looks_dead() {
        assert_eq!(
            (tenth(0.4), tenth(0.0), tenth(20.0), tenth(40.0)),
            (1, 0, 10, 10)
        );
    }

    #[test]
    fn items_land_in_their_slots() {
        let mut person = Person::stranger("Ada");
        let item = |slot| Item {
            id: "minecraft:diamond_sword".into(),
            count: 1,
            slot,
        };
        fill_bags(
            &mut person,
            [0, 9, 35, 103, 100, -106, 400].map(item).into(),
        );
        assert!(person.hotbar[0].is_some() && person.bag[0].is_some() && person.bag[26].is_some());
        assert!(person.armour[0].is_some() && person.armour[3].is_some());
        assert!(person.armour[1].is_none());
    }
}

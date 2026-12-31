//! İşletim sisteminin tarayıcı görünümü, GPUI penceresinin içinde (Mac'te WKWebView, Windows'ta
//! WebView2). Sayfaya betik eklenmez, içeriği okunmaz, sayfadan bize bir kapı açılmaz: yalnızca
//! adres, açıldı/açılamadı ve indirme haberi gelir.
//!
//! Buradaki her çağrı arayüzün kilidi dışında yapılmalı: Windows, görünümü açarken ve kapatırken
//! pencerenin öteki iletilerini de işler.
// Görünümü olmayan yerde çoğu yalnız denemelerde kullanılır.
#![cfg_attr(not(webview), allow(dead_code))]

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    path::PathBuf,
    rc::Rc,
};

/// Görünümden gelen haber; sırası bozulmaz.
#[derive(Debug, PartialEq)]
pub enum Heard {
    /// Sayfa gelmeye başladı.
    Started,
    Finished,
    /// Sayfa açılamadı.
    Broken,
    /// Sayfa yeni pencere istedi; aynı görünümde açılacak.
    Open(String),
    Downloading(String),
    Downloaded(PathBuf),
    /// Bu uzantıda dosya alınmaz.
    Refused(String),
    /// İndirme yarıda kaldı.
    Lost(String),
}

/// Pencereye göre, mantıksal piksel: x, y, en, boy.
pub type Place = [f32; 4];

/// Arayüzle görünümün ortak yeri.
#[derive(Default)]
pub struct Slot {
    view: RefCell<Option<native::View>>,
    pub heard: RefCell<VecDeque<Heard>>,
    /// Uygulamanın penceresi; ekran çizilince bilinir.
    pub parent: RefCell<Option<native::Parent>>,
    /// Sayfanın durması gereken yer; ekran çizildikçe yazılır.
    pub place: Cell<Option<Place>>,
    placed: Cell<Option<Place>>,
    pub shown: Cell<bool>,
    /// Bulunulan adres, geri ve ileri gidilebilir mi.
    pub at: RefCell<String>,
    pub back: Cell<bool>,
    pub forward: Cell<bool>,
}

/// Görünüm açılırken bilinmesi gerekenler.
pub struct Wish {
    pub url: String,
    /// İnebilecek dosyaların uzantıları.
    pub ends: &'static [&'static str],
    /// İnenlerin geçici klasörü.
    pub inbox: PathBuf,
    /// Çerezler ve önbellek (Windows).
    pub data: PathBuf,
}

impl Slot {
    pub fn open(self: &Rc<Self>, parent: native::Parent, wish: Wish) -> Result<(), String> {
        let place = self.place.get().unwrap_or([0.0, 0.0, 800.0, 600.0]);
        let view = native::View::open(parent, place, wish, self)?;
        self.placed.set(Some(place));
        *self.view.borrow_mut() = Some(view);
        Ok(())
    }

    fn with(&self, act: impl FnOnce(&native::View)) {
        // Çağrı sırasında gelen bir haber buraya yeniden girebilir; ikincisi atlanır.
        if let Ok(view) = self.view.try_borrow()
            && let Some(view) = &*view
        {
            act(view);
        }
    }

    pub fn go(&self, url: &str) {
        self.with(|view| view.go(url));
    }

    pub fn step(&self, way: Way) {
        self.with(|view| view.step(way));
    }

    /// Yeri ve görünürlüğü istenene getirir.
    pub fn settle(&self) {
        let place = self.place.get();
        if let Some(to) = place.filter(|_| place != self.placed.get()) {
            self.with(|view| {
                view.place(to);
                self.placed.set(place);
            });
        }
        self.with(|view| view.show(self.shown.get()));
    }

    /// Yazı yeniden arayüzün alanlarına gitsin.
    pub fn give_focus_back(&self) {
        self.with(native::View::give_focus_back);
    }

    /// Adresi ve geri/ileri düğmelerini tazeler. Tek sayfalık siteler adresi haber vermeden
    /// değiştirir.
    pub fn look(&self) {
        self.with(|view| {
            let (url, back, forward) = view.whereabouts();
            if let Some(url) = url {
                *self.at.borrow_mut() = url;
            }
            self.back.set(back);
            self.forward.set(forward);
        });
    }

    /// Çerezler, önbellek ve sitelerin öteki kayıtları.
    pub fn forget(&self) {
        self.with(native::View::forget);
    }

    pub fn close(&self) {
        let _view = self.view.take();
    }

    fn say(&self, heard: Heard) {
        self.heard.borrow_mut().push_back(heard);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    Back,
    Forward,
    Again,
}

/// Görünümde açılabilecek adres: yalnız http(s). `about:` ve `blob:` sayfaların kendi içindeki
/// çerçeveleridir.
pub fn may_open(url: &str) -> bool {
    let scheme = url.split(':').next().unwrap_or_default();
    ["https", "http", "about", "blob"]
        .iter()
        .any(|good| scheme.eq_ignore_ascii_case(good))
}

/// Çubukta gösterilen alan adı; `true`: bağlantı şifreli. Adresteki kullanıcı adı alan adı sanılmaz.
pub fn host(url: &str) -> Option<(String, bool)> {
    let (scheme, rest) = url.split_once("://")?;
    let whole = rest.split(['/', '?', '#', '\\']).next()?;
    let name = whole.rsplit('@').next()?;
    let safe = scheme.eq_ignore_ascii_case("https");
    (!name.is_empty()).then(|| (name.to_lowercase(), safe))
}

/// İnecek dosyanın düz adı. `Err`: alınmayan uzantı, söylenecek adıyla.
pub fn file_name(suggested: &str, ends: &[&str]) -> Result<String, String> {
    let plain = suggested.rsplit(['/', '\\']).next().unwrap_or_default();
    let strange = |c: char| c.is_control() || "<>:\"|?*".contains(c);
    let name: String = plain
        .chars()
        .map(|c| if strange(c) { '_' } else { c })
        .collect();
    let name = name.trim_matches([' ', '.']);
    let right = name.rsplit_once('.').is_some_and(|(stem, end)| {
        !stem.is_empty() && ends.iter().any(|good| end.eq_ignore_ascii_case(good))
    });
    let shown: String = name.chars().take(80).collect();
    match right && name.len() < 180 {
        true => Ok(name.to_owned()),
        false => Err(shown),
    }
}

/// Bilgisayarda tarayıcı görünümü var mı? Windows 10'da WebView2 eksik olabilir.
pub fn is_here() -> bool {
    static HERE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HERE.get_or_init(native::is_here)
}

#[cfg(webview)]
pub mod native {
    use std::{
        cell::{Cell, RefCell},
        fs,
        path::{Path, PathBuf},
        rc::Rc,
    };

    use wry::{
        NewWindowResponse, PageLoadEvent, PermissionResponse, Rect, WebContext, WebView,
        WebViewBuilder,
        dpi::{LogicalPosition, LogicalSize},
        raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle},
    };

    use super::{Heard, Place, Slot, Way, Wish, file_name, may_open};

    /// Uygulamanın penceresi. Tek penceremiz vardır, görünüm ondan önce kapanır.
    pub struct Parent(RawWindowHandle);

    impl Parent {
        pub fn of(window: &gpui::Window) -> Option<Self> {
            let handle = HasWindowHandle::window_handle(window).ok()?;
            Some(Self(handle.as_raw()))
        }
    }

    impl HasWindowHandle for Parent {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // Güvenli: pencere uygulamayla yaşar, `Parent` ise yalnız görünüm açılırken.
            Ok(unsafe { WindowHandle::borrow_raw(self.0) })
        }
    }

    pub struct View {
        web: WebView,
        /// Windows'ta çerezlerin klasörünü tutar.
        _context: WebContext,
        visible: Cell<bool>,
    }

    #[cfg(windows)]
    pub fn is_here() -> bool {
        use webview2_com::{
            Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString,
            take_pwstr,
        };
        use windows_core::{PCWSTR, PWSTR};
        let mut version = PWSTR::null();
        let asked =
            unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version) };
        asked.is_ok() && !take_pwstr(version).is_empty()
    }

    #[cfg(target_os = "macos")]
    pub fn is_here() -> bool {
        true
    }

    fn rect([x, y, wide, high]: Place) -> Rect {
        Rect {
            position: LogicalPosition::new(f64::from(x), f64::from(y)).into(),
            size: LogicalSize::new(f64::from(wide.max(1.0)), f64::from(high.max(1.0))).into(),
        }
    }

    /// Her inen dosya kendi klasörüne: aynı adlı ikisi karışmasın.
    fn room(inbox: &Path) -> Option<PathBuf> {
        (1..10_000).find_map(|i| {
            let folder = inbox.join(format!("site-{i}"));
            fs::create_dir_all(inbox).ok()?;
            fs::create_dir(&folder).ok().map(|()| folder)
        })
    }

    impl View {
        pub fn open(
            parent: Parent,
            place: Place,
            wish: Wish,
            slot: &Rc<Slot>,
        ) -> Result<Self, String> {
            let mut context = WebContext::new(Some(wish.data));
            let say = |slot: &Rc<Slot>| {
                let slot = Rc::downgrade(slot);
                move |heard| {
                    if let Some(slot) = slot.upgrade() {
                        slot.say(heard);
                    }
                }
            };
            let (page, window, begin, done) = (say(slot), say(slot), say(slot), say(slot));
            // Mac bitiş haberinde dosyanın yerini söylemiyor; başlayanlar burada tutulur.
            let going: Rc<RefCell<Vec<(String, PathBuf)>>> = Rc::default();
            let started = going.clone();
            let (ends, inbox) = (wish.ends, wish.inbox);
            let builder = WebViewBuilder::new_with_web_context(&mut context)
                .with_url(&wish.url)
                .with_bounds(rect(place))
                .with_visible(false)
                .with_focused(false)
                .with_background_color((20, 24, 28, 255))
                .with_devtools(false)
                .with_navigation_handler(|url| may_open(&url))
                .with_new_window_req_handler(move |url, _| {
                    if may_open(&url) {
                        window(Heard::Open(url));
                    }
                    NewWindowResponse::Deny
                })
                .with_permission_handler(|_| PermissionResponse::Deny)
                .with_on_page_load_handler(move |event, _| {
                    page(match event {
                        PageLoadEvent::Started => Heard::Started,
                        PageLoadEvent::Finished => Heard::Finished,
                    });
                })
                .with_download_started_handler(move |url, path| {
                    let suggested = path.file_name().unwrap_or_default().to_string_lossy();
                    let name = match file_name(&suggested, ends) {
                        Ok(name) => name,
                        Err(shown) => {
                            begin(Heard::Refused(shown));
                            return false;
                        }
                    };
                    let Some(folder) = room(&inbox) else {
                        begin(Heard::Lost(name));
                        return false;
                    };
                    *path = folder.join(&name);
                    started.borrow_mut().push((url, path.clone()));
                    begin(Heard::Downloading(name));
                    true
                })
                .with_download_completed_handler(move |url, path, whole| {
                    let mut going = going.borrow_mut();
                    let at = (going.iter())
                        .position(|(from, to)| path.as_ref().map_or(*from == url, |p| p == to));
                    let Some((_, to)) = at.map(|at| going.remove(at)) else {
                        return;
                    };
                    let whole = whole && to.is_file();
                    let name = to.file_name().unwrap_or_default().to_string_lossy();
                    done(match whole {
                        true => Heard::Downloaded(to.clone()),
                        false => Heard::Lost(name.into_owned()),
                    });
                });
            #[cfg(target_os = "macos")]
            let builder = {
                use wry::WebViewBuilderExtDarwin;
                // macOS 14'ten beri ayrı kayıt alanı; öncesinde uygulamanın ortak alanı.
                builder.with_data_store_identifier(*b"SliceGame-Eklent")
            };
            #[cfg(windows)]
            let builder = {
                use wry::WebViewBuilderExtWindows;
                // wry SmartScreen'i kendiliğinden kapatıyor; indirme yapılan sayfada açık kalsın.
                builder.with_additional_browser_args("--disable-features=msWebOOUI,msPdfOOUI")
            };
            let web = builder.build_as_child(&parent);
            let web = web.map_err(|e| format!("Tarayıcı görünümü açılamadı: {e}"))?;
            #[cfg(windows)]
            watch_failures(&web, say(slot));
            Ok(Self {
                web,
                _context: context,
                visible: Cell::new(false),
            })
        }

        pub fn go(&self, url: &str) {
            let _ = self.web.load_url(url);
        }

        pub fn step(&self, way: Way) {
            let _ = match way {
                Way::Back => self.web.go_back(),
                Way::Forward => self.web.go_forward(),
                Way::Again => self.web.reload(),
            };
        }

        pub fn place(&self, place: Place) {
            let _ = self.web.set_bounds(rect(place));
        }

        pub fn show(&self, on: bool) {
            if self.visible.replace(on) == on {
                return;
            }
            if !on {
                // Gizlenen sayfada yazı kaybolmasın.
                self.give_focus_back();
            }
            let _ = self.web.set_visible(on);
        }

        pub fn give_focus_back(&self) {
            let _ = self.web.focus_parent();
        }

        pub fn whereabouts(&self) -> (Option<String>, bool, bool) {
            let can = |answer: wry::Result<bool>| answer.unwrap_or(false);
            let url = self.web.url().ok().filter(|url| !url.is_empty());
            (
                url,
                can(self.web.can_go_back()),
                can(self.web.can_go_forward()),
            )
        }

        pub fn forget(&self) {
            let _ = self.web.clear_all_browsing_data();
        }
    }

    /// Açılamayan sayfa. Vazgeçilen gezinme (indirmeye dönüşen, engellenen, yenisi başlayan)
    /// sayılmaz.
    #[cfg(windows)]
    fn watch_failures(web: &WebView, say: impl Fn(Heard) + 'static) {
        use webview2_com::{
            Microsoft::Web::WebView2::Win32::{
                COREWEBVIEW2_WEB_ERROR_STATUS, COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED,
                COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
                COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN,
            },
            NavigationCompletedEventHandler,
        };
        use wry::WebViewExtWindows;
        let handler = NavigationCompletedEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                let (mut fine, mut why) = (Default::default(), COREWEBVIEW2_WEB_ERROR_STATUS(0));
                unsafe {
                    args.IsSuccess(&mut fine)?;
                    args.WebErrorStatus(&mut why)?;
                }
                let dropped = [
                    COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
                    COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED,
                    COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN,
                ];
                if !fine.as_bool() && !dropped.contains(&why) {
                    say(Heard::Broken);
                }
            }
            Ok(())
        }));
        let mut token = Default::default();
        let _ = unsafe { web.webview().add_NavigationCompleted(&handler, &mut token) };
    }
}

/// Linux'ta (ve orada yapılan Windows deneme paketinde) görünüm yoktur; site kullanıcının tarayıcısında açılır.
#[cfg(not(webview))]
pub mod native {
    use std::rc::Rc;

    use super::{Place, Slot, Way, Wish};

    pub struct Parent;

    impl Parent {
        pub fn of(_: &gpui::Window) -> Option<Self> {
            Some(Self)
        }
    }

    pub enum View {}

    pub fn is_here() -> bool {
        false
    }

    impl View {
        pub fn open(_: Parent, _: Place, _: Wish, _: &Rc<Slot>) -> Result<Self, String> {
            Err("Bu bilgisayarda tarayıcı görünümü yok.".into())
        }
        pub fn go(&self, _: &str) {}
        pub fn step(&self, _: Way) {}
        pub fn place(&self, _: Place) {}
        pub fn show(&self, _: bool) {}
        pub fn give_focus_back(&self) {}
        pub fn whereabouts(&self) -> (Option<String>, bool, bool) {
            match *self {}
        }
        pub fn forget(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_pages_open() {
        for good in ["https://umod.org", "HTTP://a.b/", "about:blank", "blob:x"] {
            assert!(may_open(good), "{good}");
        }
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,x",
            "steam://run/1",
            "ms-settings:",
            "",
        ] {
            assert!(!may_open(bad), "{bad}");
        }
    }

    #[test]
    fn the_shown_name_is_where_the_password_goes() {
        let is = |url: &str| host(url).map(|(name, _)| name);
        assert_eq!(
            host("https://Codefling.com/login?x=1"),
            Some(("codefling.com".into(), true))
        );
        assert_eq!(
            is("https://codefling.com@kotu.net/codefling.com").as_deref(),
            Some("kotu.net")
        );
        assert_eq!(
            is("https://kotu.net\\@codefling.com").as_deref(),
            Some("kotu.net")
        );
        assert_eq!(
            host("http://127.0.0.1:81/"),
            Some(("127.0.0.1:81".into(), false))
        );
        assert_eq!(is("about:blank"), None);
    }

    #[test]
    fn only_plugin_files_come_down() {
        let rust = ["cs", "zip"];
        let is = |name: &str| file_name(name, &rust);
        assert_eq!(is("Kits.cs").as_deref(), Ok("Kits.cs"));
        assert_eq!(is("Köy Paketi.ZIP").as_deref(), Ok("Köy Paketi.ZIP"));
        assert_eq!(is("..\\..\\a/b/Kits.cs").as_deref(), Ok("Kits.cs"));
        assert_eq!(is("a:b?.cs").as_deref(), Ok("a_b_.cs"));
        for bad in ["kurulum.exe", "Kits.cs.exe", "cs", ".cs", "", "a.cs/.."] {
            assert!(is(bad).is_err(), "{bad}");
        }
        assert!(file_name("mod.jar", &rust).is_err() && file_name("mod.jar", &["jar"]).is_ok());
    }
}

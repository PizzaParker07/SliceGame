//! Klavye kısayolları ve macOS'un ekranın üstündeki menüsü.

use crate::{filepage::Next, shell::Shell};
use gpui::{App, KeyBinding, Menu, MenuItem, OsAction, Window, actions};

actions!(
    slicegame,
    [
        Quit, Hide, HideOthers, Close, Minimize, Zoom, FullScreen, Paste
    ]
);

pub fn install(cx: &mut App) {
    if cfg!(target_os = "macos") {
        cx.bind_keys([KeyBinding::new("cmd-v", Paste, None)]);
        menu(cx);
    } else {
        cx.bind_keys([KeyBinding::new("ctrl-v", Paste, None)]);
    }
}

fn menu(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| front(cx, leave));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &Close, cx| front(cx, leave));
    cx.on_action(|_: &Minimize, cx| front(cx, |window, _| window.minimize_window()));
    cx.on_action(|_: &Zoom, cx| front(cx, |window, _| window.zoom_window()));
    cx.on_action(|_: &FullScreen, cx| front(cx, |window, _| window.toggle_fullscreen()));
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-w", Close, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("ctrl-cmd-f", FullScreen, None),
    ]);
    cx.set_menus([
        Menu::new("SliceGame").items([
            MenuItem::action("SliceGame'i Gizle", Hide),
            MenuItem::action("Diğerlerini Gizle", HideOthers),
            MenuItem::separator(),
            MenuItem::action("SliceGame'den Çık", Quit),
        ]),
        Menu::new("Düzen").items([MenuItem::os_action("Yapıştır", Paste, OsAction::Paste)]),
        Menu::new("Pencere").items([
            MenuItem::action("Küçült", Minimize),
            MenuItem::action("Büyüt", Zoom),
            MenuItem::action("Tam Ekran", FullScreen),
            MenuItem::separator(),
            MenuItem::action("Kapat", Close),
        ]),
    ]);
}

/// Tek pencere kapanınca uygulama da kapanır. Kaydedilmemiş dosya varsa önce sorulur.
fn leave(window: &mut Window, cx: &mut App) {
    match window.root::<Shell>().flatten() {
        Some(shell) => shell.update(cx, |shell, cx| shell.leave_file(Next::Quit, cx)),
        None => window.remove_window(),
    }
}

/// Eylem pencere güncellenirken gelebilir; iş bitince yapılır.
fn front(cx: &mut App, act: fn(&mut Window, &mut App)) {
    cx.defer(move |cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, cx| act(window, cx));
        }
    });
}

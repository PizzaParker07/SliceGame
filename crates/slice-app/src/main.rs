#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod again;
mod art;
mod backups;
mod bag;
mod bring;
mod carbon;
mod coast;
mod data;
mod editor;
mod filedraw;
mod filepage;
mod filters;
mod frames;
mod game;
mod guests;
mod harms;
mod icons;
mod incidents;
mod invite;
mod island;
mod keys;
mod link;
mod live;
mod map;
mod map_page;
mod motion;
mod options;
mod pages;
mod people;
mod places;
mod players;
mod plugins;
mod power;
mod pulse;
mod rustgame;
mod setup;
mod sheet;
mod shell;
mod solid;
mod sound;
mod staff;
mod store;
mod tiles;
mod typing;
mod ui;
mod wear;
mod web;
mod webview;
mod wipe;
mod wipes;

use std::borrow::Cow;

use gpui::{
    App, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions, point,
    prelude::*, px, size,
};

fn main() {
    // Sunucu kurmadan gezmek için: slicegame --ornek
    let sample = std::env::args().any(|a| a == "--ornek");
    bring::sweep();
    gpui_platform::application()
        .with_assets(icons::Icons)
        // Tek penceremiz var. macOS'ta da pencere kapanınca uygulama kapansın; sunucular serviste.
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            let fonts: [&'static [u8]; 5] = [
                include_bytes!("../assets/fonts/Geist-Regular.ttf"),
                include_bytes!("../assets/fonts/Geist-Medium.ttf"),
                include_bytes!("../assets/fonts/Geist-SemiBold.ttf"),
                include_bytes!("../assets/fonts/Geist-Bold.ttf"),
                include_bytes!("../assets/fonts/GeistMono-Regular.ttf"),
            ];
            cx.text_system()
                .add_fonts(fonts.map(Cow::Borrowed).to_vec())
                .expect("gömülü yazı tipleri geçerli");
            keys::install(cx);
            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            let window = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(1180.), px(720.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("SliceGame".into()),
                        // Başlık çubuğu yok; pencere düğmelerini kendimiz çiziyoruz. macOS kendi
                        // düğmelerini çizer; onlar başlığın üstündeki boş şeride oturur.
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(14.), px(6.))),
                    }),
                    // macOS: şeridi sürüklemek ve çift tıklamak bizde (`Shell::frame`).
                    app_owns_titlebar_drag: true,
                    window_decorations: Some(WindowDecorations::Client),
                    ..Default::default()
                },
                move |window, cx| {
                    let shell = cx.new(|cx| shell::Shell::new(sample, cx));
                    // İşletim sisteminin kapatması da (Alt+F4, görev çubuğu) kaydetmeden gitmesin.
                    let own = shell.downgrade();
                    window.on_window_should_close(cx, move |_, cx| {
                        let ask = |shell: &mut shell::Shell, cx: &mut gpui::Context<_>| {
                            let free = !shell.files.dirty;
                            if !free {
                                shell.leave_file(filepage::Next::Quit, cx);
                            }
                            free
                        };
                        own.update(cx, ask).unwrap_or(true)
                    });
                    shell
                },
            );
            cx.spawn(async move |cx| {
                window.await.expect("pencere açılamadı");
                cx.update(|cx| cx.activate(true));
            })
            .detach();
        });
}

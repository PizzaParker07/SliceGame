#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod art;
mod backups;
mod data;
mod game;
mod guests;
mod harms;
mod icons;
mod island;
mod link;
mod live;
mod map;
mod map_page;
mod motion;
mod pages;
mod places;
mod plugins;
mod setup;
mod shell;
mod solid;
mod sound;
mod tiles;
mod ui;

use std::borrow::Cow;

use gpui::{
    App, Bounds, TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions, prelude::*, px,
    size,
};

fn main() {
    // Sunucu kurmadan gezmek için: slicegame --ornek
    let sample = std::env::args().any(|a| a == "--ornek");
    gpui_platform::application()
        .with_assets(icons::Icons)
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
            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            let window = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(1180.), px(720.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("SliceGame".into()),
                        // Başlık çubuğu yok; pencere düğmelerini kendimiz çiziyoruz.
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    window_decorations: Some(WindowDecorations::Client),
                    ..Default::default()
                },
                move |_, cx| cx.new(|cx| shell::Shell::new(sample, cx)),
            );
            cx.spawn(async move |cx| {
                window.await.expect("pencere açılamadı");
                cx.update(|cx| cx.activate(true));
            })
            .detach();
        });
}

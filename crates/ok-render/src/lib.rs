//! Рендер OpenKeeper-rs.
//!
//! Порт: `toniarts.openkeeper.view.*` — этап 1: карта тайлами.

pub mod map_view;

use std::sync::Arc;

pub use map_view::OkWorldPlugin;

/// Запуск bevy-приложения мира (порт Main.startup, этап 1).
pub fn run_world(kwd: Arc<ok_assets::kwd::KwdFile>, shot: Option<(String, f32)>) {
    let mut app = bevy::app::App::new();
    app.add_plugins(bevy::DefaultPlugins.set(bevy::window::WindowPlugin {
        primary_window: Some(bevy::window::Window {
            title: "OpenKeeper-rs".into(),
            ..Default::default()
        }),
        ..Default::default()
    }))
    .add_plugins(OkWorldPlugin { kwd, shot });
    app.run();
}

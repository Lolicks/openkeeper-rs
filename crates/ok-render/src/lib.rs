//! Рендер OpenKeeper-rs.
//!
//! Direct3D 9 (как оригинальный DK2): работает на оборудовании эпохи игры,
//! включая Intel HD Graphics и всё, что умеет D3D9. Для других платформ
//! предусмотрен трейт-бэкенд (см. `renderer`).
//!
//! Порт: `toniarts.openkeeper.view.*` (этап 1 — карта тайлами).
//!
//! Окно, ввод и D3D9 живут только на Windows. На других платформах
//! проверяются платформо-независимые части (логика вида, HUD, меню), а
//! неиспользуемые Windows-функции не считаются мёртвым кодом.
#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

mod activity_sound;
pub mod ceiling;
pub mod campaign;
pub mod charred;
pub mod deform;
pub mod hover_tooltip;
pub mod hud;
pub mod hud_assets;
mod hud_original_top;
pub mod palette;
pub mod interaction_modes;
pub mod light_modulator;
mod launch;

#[cfg(windows)]
pub use launch::{report_level_startup_failure, show_error};
pub mod map_tile_effects;
pub mod pause_menu;
#[cfg(any(windows, test))]
mod hand_projection;
pub mod hand_view;
mod creature_view;
pub mod cursor;
pub mod cutscene;
mod cinematic_rail;
pub mod disco_view;
mod effect_clip;
pub mod effects;
#[cfg(any(windows, test))]
mod frame_profile;
pub mod frontend;
pub mod full_moon;
pub mod game_sound;
pub mod menu;
pub mod menu_assets;
pub mod mesh_cache;
pub mod messages;
pub mod minimap;
mod movie_stream;
pub mod player_camera;
pub mod possession_walk_cycle;
pub mod room_action_effects;
pub mod room_floor;
pub mod room_wall;
pub mod scene;
pub mod tex_cache;
mod tile_picker;
pub mod torch;
pub mod torch_flame;
pub mod ui_draw;
pub mod water;
pub mod workshop_camera_cycler;

/// Экранный UI: команды `ok-ui` и их упаковка в батчи вершин D3D9.
pub use ui_draw::{BatchTexture, DrawCommand, DrawKind, UiBatch, UiVertex};

#[cfg(windows)]
pub mod d3d9;

/// Запуск мира: окно + рендер + ввод (порт Main.startup, этап 1).
#[cfg(windows)]
pub fn run_world(
    kwd: std::sync::Arc<ok_assets::kwd::KwdFile>,
    dk2_root: std::path::PathBuf,
    shot: Option<(String, f32)>,
    look: Option<[f32; 2]>,
    zoom: Option<f32>,
) -> Result<u8, String> {
    scene::run(kwd, dk2_root, shot, look, zoom)
}

//! Рендер OpenKeeper-rs.
//!
//! Direct3D 9 (как оригинальный DK2): работает на оборудовании эпохи игры,
//! включая Intel HD Graphics и всё, что умеет D3D9. Для других платформ
//! предусмотрен трейт-бэкенд (см. `renderer`).
//!
//! Порт: `toniarts.openkeeper.view.*` (этап 1 — карта тайлами).

pub mod scene;

#[cfg(windows)]
pub mod d3d9;

/// Запуск мира: окно + рендер + ввод (порт Main.startup, этап 1).
pub fn run_world(kwd: std::sync::Arc<ok_assets::kwd::KwdFile>, shot: Option<(String, f32)>) {
    scene::run(kwd, shot);
}

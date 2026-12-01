//! Игровая логика OpenKeeper-rs.
//!
//! Порт: `toniarts.openkeeper.game.*` — мир, комнаты, игровой цикл.

#[path = "loop.rs"]
pub mod game_loop;

pub mod dungeon_heart;
pub mod map_data;
pub mod navigation;
pub mod world;

pub use game_loop::GameLoopManager;
pub use map_data::MapData;
pub use world::World;

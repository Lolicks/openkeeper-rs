//! Игровая логика OpenKeeper-rs.
//!
//! Порт: `toniarts.openkeeper.game.*` — мир, комнаты, игровой цикл.

#[path = "loop.rs"]
pub mod game_loop;

pub mod dungeon_heart;
pub mod game_time;
pub mod game_timer;
pub mod keeper;
pub mod map_data;
pub mod navigation;
pub mod player_mana;
pub mod researchable;
pub mod tile_work;
pub mod world;

pub use game_loop::GameLoopManager;
pub use game_time::{GameTimeController, GameTimeCounter, IGameTimer};
pub use game_timer::GameTimer;
pub use keeper::Keeper;
pub use map_data::MapData;
pub use player_mana::PlayerManaControl;
pub use world::World;

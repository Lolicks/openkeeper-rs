//! Игровая логика OpenKeeper-rs.
//!
//! Порт: `toniarts.openkeeper.game.*` — мир, комнаты, игровой цикл.

#[path = "loop.rs"]
pub mod game_loop;

pub mod cheat_console;
pub mod dungeon_heart;
pub mod game_time;
pub mod game_timer;
pub mod fullscreen_map;
pub mod keeper;
pub mod keeper_cards_snapshot;
pub mod hover_tooltip;
pub mod input_preview;
pub mod level_simulation;
pub mod live_sim_worker;
pub mod map_data;
pub mod map_scene_snapshot;
pub mod movement;
pub mod navigation;
pub mod player_gold;
pub mod player_hand_input;
pub mod player_mana;
pub mod player_research;
pub mod player_stats;
pub mod presentation_snapshot;
pub mod researchable;
pub mod text_parameters;
pub mod room;
pub mod scene_entities;
pub mod tile_selection;
pub mod tile_work;
#[path = "world/triggers_logic.rs"]
pub mod triggers_logic;
pub mod world;

pub use game_loop::GameLoopManager;
pub use game_time::{GameTimeController, GameTimeCounter, IGameTimer};
pub use game_timer::GameTimer;
pub use keeper::Keeper;
pub use player_gold::PlayerGoldControl;
pub use player_mana::PlayerManaControl;
pub use player_research::PlayerResearchControl;
pub use player_stats::PlayerStatsControl;
pub use room::{IRoomController, ObjectType, RoomListener};
pub use triggers_logic::{TriggerEvent, TriggerState, TriggerSystem};
pub use world::{
    GameEvent, GameEventEntity, GameEventType, GameEventListener, GameEventListenerRef, GameResult,
    ThingFlag, World,
};

//! Шина игровых событий: порт `GameEventType`, `GameEvent` и
//! `GameEventService` (OpenKeeper, GPL-3.0-or-later).
//!
//! В Java логика не трогает звук и вид: она создаёт `GameEvent`, а клиент сам
//! решает, что с ним делать. Здесь то же самое — `World` складывает события в
//! очередь (`take_game_events`), а подписчики (`GameEventListener`) получают
//! их сразу при публикации.
//!
//! `GameEventType` повторяет `game/event/GameEventType.java` по порядку
//! вариантов; расширения Rust стоят в конце: [`GameEventType::DoorDestroyed`]
//! (в Java `DOOR_DESTROYED` — условие триггера, которое опрашивает
//! `DoorTriggerControl`, отдельного `GameEventType` там нет; в порте событие
//! удобнее публиковать из `World::remove_door`) и
//! [`GameEventType::RoomWanted`] — наблюдаемость порта по аудиту: в Java
//! `RoomWanted` — только внутреннее событие шины `EventBus` для ИИ.
//!
//! Событие адресуется либо всем (`player == None`), либо одному хранителю
//! (`emitToPlayer` в Java).

use std::sync::{Arc, Mutex};

use ok_assets::kwd::catalog::Material;

use super::{World, WorldCreatureId, WorldDoorId, WorldObjectId};
use crate::movement::position_tile;

/// Порт `GameEvent.ThingFlag`: тип сущности, о которой событие.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThingFlag {
    Creature,
    Object,
    Door,
    Trap,
    Room,
    Terrain,
    Shot,
    KeeperSpell,
}

/// Стабильная ссылка на сущность в событии.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameEventEntity {
    Creature(WorldCreatureId),
    Object(WorldObjectId),
    Door(WorldDoorId),
    /// Комната адресуется номером инстанса (`RoomInstance` в `World::rooms`).
    Room(u32),
}

/// Порт `GameEventType` один в один (порядок вариантов сохранён).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameEventType {
    // Creatures, the subject is the creature type
    CreatureLevelUp,
    CreatureLand,
    /// A creature turned on its keeper, only that keeper gets this
    CreatureRebelled,
    /// A Vampire rose in a Graveyard, only the keeper of the Graveyard gets this
    GraveyardVampireRisen,
    /// A creature left the dungeon for good, only its keeper gets this
    CreatureLeft,
    /// The creature took damage. Not restarted while the previous one of the same creature still goes on.
    CreatureHurt,
    CreatureDie,
    /// A prisoner died and rose as a Skeleton, only the keeper of the Prison gets this
    PrisonSkeletonRisen,
    CreatureClaimTile,
    CreatureReinforceWall,
    /// A creature sulks in its lair
    CreatureSulk,
    /// The subject is the attacker's creature type, the target is the victim
    MeleeHit,

    // Hand, the subject is the creature or object type
    PickedUp,
    Dropped,
    Slapped,
    /// A hand of a player slapped something, only that player gets this
    HandSlap,
    /// A player tagged tiles, only that player gets this
    TilesTagged,

    // Shots and spells
    /// The subject is a shot type or a keeper spell
    ShotLaunch,
    /// The subject is the shot type, the target is the victim
    ShotHit,
    ImpsCreated,
    /// A Call to Arms banner calls its creatures, the entity is the banner
    CallToArms,
    /// Some creatures can't get to the Call to Arms banner, only its keeper gets this
    CallToArmsUnreachable,
    /// An alarm was raised for a keeper (his Alarm Trap went off), only that keeper gets this
    AlarmRaised,

    // The Torture Chamber
    /// A victim on the Electric Chair gets a shock, the subject is the chair and the target the victim
    TortureElectrocuted,
    /// A victim on the Torture Wheel, sent on every tick. Not restarted while the previous one of the same victim
    /// still goes on.
    TortureWheel,
    /// A victim joined the keeper that tortured it, only that keeper gets this
    TortureConverted,
    /// A creature joined the enemy that tortured it, only the keeper it left gets this
    TortureConvertedByEnemy,

    // Rooms and terrain, the subject is the room or the terrain
    RoomTilesLaid,
    RoomTileBuilt,
    RoomSold,
    /// A completed room capture, delivered only to its new owner.
    RoomCaptured,
    TerrainDestroyed,

    // Temple
    /// A creature was dropped into the pool, the subject is the creature type
    CreatureSacrificed,
    /// The sacrifices completed a recipe, the subject is the room, at the reward's tile
    SacrificeReward,
    /// The mentor's verdict on a sacrifice, only the temple's owner gets this. The subject id is the speech id of the
    /// recipe, or 1 when no recipe matched.
    SacrificeSpeech,

    /// An eligible Portal has started its creature attraction build-up.
    PortalPreparing,

    // The Casino
    /// A gambler became the big winner, the place is the winner's
    CasinoJackpot,
    /// A gambler became the big winner, only its keeper gets this
    CasinoJackpotAnnounced,
    /// A Casino went into disco mode, the subject is the room and the place its centre
    CasinoDiscoStart,
    /// The disco of a Casino is over, the subject is the room and the place its centre
    CasinoDiscoEnd,
    /// Fireworks go off over a tile of a Casino that is in disco mode
    CasinoFireworks,

    /// A special was successfully activated; the subject is its object type.
    SpecialActivated,

    /// Расширение Rust: дверь уничтожена (условие триггера `DOOR_DESTROYED`).
    DoorDestroyed,

    /// Расширение Rust (наблюдаемость порта, по аудиту): существам нужна
    /// комната. В Java `RoomWanted` — не `GameEventType`, а внутреннее
    /// событие шины `EventBus` (`ServerEvents.ROOM_WANTED`), которое
    /// слушает только `KeeperAiSystem`; отдельного события игроку там нет.
    /// Здесь событие публикуется адресату-хранителю, субъект — тип
    /// (id) комнаты, о которой просят (0, если вид просьбы не картируется).
    RoomWanted,
}

/// Порт `GameEvent`: что случилось и с чем.
#[derive(Debug, Clone, PartialEq)]
pub struct GameEvent {
    pub event_type: GameEventType,
    /// Порт `GameEvent.subjectKind`; `None` — предмета нет.
    pub subject_kind: Option<ThingFlag>,
    /// Порт `GameEvent.subjectId`.
    pub subject_id: i32,
    /// Порт `GameEvent.targetKind`.
    pub target_kind: Option<ThingFlag>,
    /// Порт `GameEvent.targetId`.
    pub target_id: i32,
    /// Материал типа цели (Rust): Java `GameEventSounds.getMaterial` берёт
    /// его из KWD по `targetKind`/`targetId`. Для ударов и попаданий он
    /// нужен подписчику, чтобы выбрать звук импакта, не имея KWD под рукой.
    pub target_material: Option<Material>,
    /// Сущность, чтобы отличать события одного и того же типа.
    pub entity: Option<GameEventEntity>,
    /// Мировая позиция (`Position.position`), если у события есть место.
    pub position: Option<[f32; 3]>,
    /// Тайл события, если он известен.
    pub tile: Option<(u16, u16)>,
    /// `None` — событие видят все; `Some(player)` — только этот хранитель.
    pub player: Option<u8>,
}

impl GameEvent {
    pub fn new(event_type: GameEventType) -> Self {
        Self {
            event_type,
            subject_kind: None,
            subject_id: 0,
            target_kind: None,
            target_id: 0,
            target_material: None,
            entity: None,
            position: None,
            tile: None,
            player: None,
        }
    }

    /// `GameEventService.emitToPlayer`.
    pub fn to_player(mut self, player_id: u8) -> Self {
        self.player = Some(player_id);
        self
    }

    pub fn at_position(mut self, position: [f32; 3]) -> Self {
        self.position = Some(position);
        self.tile = position_tile([position[0], position[2]]);
        self
    }

    pub fn at_tile(mut self, tile: (u16, u16)) -> Self {
        self.tile = Some(tile);
        self
    }

    /// Событие о существе (`GameEventService.emit(type, entity, position)`).
    /// Позиция существа — плоскость (`Pose.position`, x/z карты).
    pub fn about_creature(
        mut self,
        id: WorldCreatureId,
        creature_id: i16,
        position: [f32; 2],
    ) -> Self {
        self.subject_kind = Some(ThingFlag::Creature);
        self.subject_id = i32::from(creature_id);
        self.entity = Some(GameEventEntity::Creature(id));
        self.at_position([position[0], super::FLOOR_HEIGHT, position[1]])
    }

    /// Событие о предмете карты.
    pub fn about_object(
        mut self,
        id: WorldObjectId,
        object_id: u8,
        position: [f32; 3],
    ) -> Self {
        self.subject_kind = Some(ThingFlag::Object);
        self.subject_id = i32::from(object_id);
        self.entity = Some(GameEventEntity::Object(id));
        self.at_position(position)
    }

    /// Событие о типе предмета, когда стабильной ссылки уже нет (например,
    /// предмет снят из мира и лежит в руке).
    pub fn about_object_type(mut self, object_id: u8, position: [f32; 3]) -> Self {
        self.subject_kind = Some(ThingFlag::Object);
        self.subject_id = i32::from(object_id);
        self.at_position(position)
    }

    /// Событие о двери.
    pub fn about_door(mut self, id: WorldDoorId, door_id: u8, tile: (u16, u16)) -> Self {
        self.subject_kind = Some(ThingFlag::Door);
        self.subject_id = i32::from(door_id);
        self.entity = Some(GameEventEntity::Door(id));
        self.at_tile(tile)
            .at_position([f32::from(tile.0), super::FLOOR_HEIGHT, f32::from(tile.1)])
    }

    /// Событие о комнате.
    pub fn about_room(mut self, room_index: u32, room_id: u8, tile: Option<(u16, u16)>) -> Self {
        self.subject_kind = Some(ThingFlag::Room);
        self.subject_id = i32::from(room_id);
        self.entity = Some(GameEventEntity::Room(room_index));
        if let Some(tile) = tile {
            self = self
                .at_tile(tile)
                .at_position([f32::from(tile.0), super::FLOOR_HEIGHT, f32::from(tile.1)]);
        }
        self
    }
}

/// Порт `GameEventService.emitEffect(effectId, position, yaw)`: эффект,
/// порождённый чистой логикой в момент такта (`OnFireSystem`,
/// `SpecialIdleEffectSystem`). Повторяет `HeartEffect`
/// (`dungeon_heart`), но с `yaw` — третьим аргументом Java.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeneratedEffect {
    pub effect_id: u16,
    pub position: [f32; 3],
    pub yaw: f32,
}

/// The two ordered audiovisual streams, transferred together to the view.
#[derive(Debug, Default)]
pub struct PresentationEvents {
    pub gameplay: Vec<GameEvent>,
    pub effects: Vec<GeneratedEffect>,
}

/// Подписчик шины событий. Как `PlayerGoldListenerRef`, держится в `Arc`,
/// чтобы его можно было снять по идентичности.
pub trait GameEventListener {
    fn on_game_event(&mut self, event: &GameEvent);
}

pub type GameEventListenerRef = Arc<Mutex<dyn GameEventListener + Send>>;

/// Очередь + подписчики. Сами события не теряются: `take` отдаёт всё, что
/// накопилось с прошлого вызова.
#[derive(Default)]
pub(super) struct GameEventBus {
    pending: Vec<GameEvent>,
    listeners: Vec<GameEventListenerRef>,
}

impl GameEventBus {
    fn emit(&mut self, event: GameEvent) {
        for listener in &self.listeners {
            listener
                .lock()
                .expect("game event listener mutex poisoned")
                .on_game_event(&event);
        }
        self.pending.push(event);
    }

    fn take(&mut self) -> Vec<GameEvent> {
        std::mem::take(&mut self.pending)
    }

    fn add_listener(&mut self, listener: GameEventListenerRef) {
        self.listeners.push(listener);
    }

    fn remove_listener(&mut self, listener: &GameEventListenerRef) {
        if let Some(index) = self
            .listeners
            .iter()
            .position(|current| Arc::ptr_eq(current, listener))
        {
            self.listeners.remove(index);
        }
    }
}

impl World {
    /// События с прошлого вызова (порт клиентской очереди `GameEvent`).
    pub fn take_game_events(&mut self) -> Vec<GameEvent> {
        self.events.take()
    }

    /// Подписаться на события; подписчик получает их сразу при публикации.
    pub fn add_game_event_listener(&mut self, listener: GameEventListenerRef) {
        self.events.add_listener(listener);
    }

    pub fn remove_game_event_listener(&mut self, listener: &GameEventListenerRef) {
        self.events.remove_listener(listener);
    }

    /// `GameEventService.emit*` — единственная точка публикации.
    pub(crate) fn emit_game_event(&mut self, event: GameEvent) {
        self.events.emit(event);
    }

    /// Drain both queues once; headless readers may still read each separately.
    pub fn take_presentation_events(&mut self) -> PresentationEvents {
        PresentationEvents {
            gameplay: self.take_game_events(),
            effects: self.take_generated_effects(),
        }
    }

    /// Эффекты с прошлого вызова (порт клиентской очереди
    /// `PlayerEntityViewState.showGeneratedEffect`): `ok-render` забирает
    /// их после такта логики и передаёт в `EffectSystem`.
    pub fn take_generated_effects(&mut self) -> Vec<GeneratedEffect> {
        std::mem::take(&mut self.pending_generated_effects)
    }

    /// `GameEventService.emitEffect` — постановка эффекта в очередь мира.
    pub(crate) fn emit_generated_effect(
        &mut self,
        effect_id: u16,
        position: [f32; 3],
        yaw: f32,
    ) {
        self.pending_generated_effects.push(GeneratedEffect {
            effect_id,
            position,
            yaw,
        });
    }

    /// `CreatureController.fireEvent(type, location)`: событие о существе
    /// (`ThingFlag.CREATURE`, id типа) в данном тайле.
    pub(crate) fn emit_creature_event(
        &mut self,
        event_type: GameEventType,
        id: WorldCreatureId,
        tile: (u16, u16),
    ) {
        let Some(creature_id) = self.creature_type_id(id) else {
            return;
        };
        self.emit_game_event(GameEvent::new(event_type).about_creature(
            id,
            creature_id,
            [f32::from(tile.0), f32::from(tile.1)],
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Recorder(Vec<GameEventType>);

    impl GameEventListener for Recorder {
        fn on_game_event(&mut self, event: &GameEvent) {
            self.0.push(event.event_type);
        }
    }

    #[test]
    fn queue_keeps_events_until_taken() {
        let mut bus = GameEventBus::default();
        assert!(bus.take().is_empty());

        bus.emit(GameEvent::new(GameEventType::PickedUp));
        bus.emit(GameEvent::new(GameEventType::Dropped).to_player(3));

        let events = bus.take();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event_type, GameEventType::PickedUp);
        assert_eq!(events[0].player, None);
        assert_eq!(events[1].event_type, GameEventType::Dropped);
        assert_eq!(events[1].player, Some(3));
        assert!(bus.take().is_empty(), "очередь отдаётся один раз");
    }

    #[test]
    fn listeners_receive_events_and_can_be_removed() {
        let mut bus = GameEventBus::default();
        let first = Arc::new(Mutex::new(Recorder(Vec::new())));
        let second = Arc::new(Mutex::new(Recorder(Vec::new())));
        let first_ref: GameEventListenerRef = first.clone();
        let second_ref: GameEventListenerRef = second.clone();
        bus.add_listener(first_ref.clone());
        bus.add_listener(second_ref.clone());

        bus.emit(GameEvent::new(GameEventType::Slapped));
        assert_eq!(first.lock().unwrap().0, vec![GameEventType::Slapped]);
        assert_eq!(second.lock().unwrap().0, vec![GameEventType::Slapped]);

        bus.remove_listener(&first_ref);
        bus.emit(GameEvent::new(GameEventType::HandSlap));
        assert_eq!(first.lock().unwrap().0, vec![GameEventType::Slapped]);
        assert_eq!(
            second.lock().unwrap().0,
            vec![GameEventType::Slapped, GameEventType::HandSlap]
        );
        // Очередь по-прежнему видит все события.
        assert_eq!(bus.take().len(), 2);
    }

    #[test]
    fn room_wanted_variant_is_addressed_to_one_player() {
        let mut bus = GameEventBus::default();
        let mut event = GameEvent::new(GameEventType::RoomWanted).to_player(4);
        event.subject_kind = Some(ThingFlag::Room);
        event.subject_id = 2;
        bus.emit(event);

        let events = bus.take();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::RoomWanted);
        assert_eq!(events[0].player, Some(4));
        assert_eq!(events[0].subject_kind, Some(ThingFlag::Room));
        assert_eq!(events[0].subject_id, 2);
    }

    #[test]
    fn event_helpers_fill_subject_and_place() {
        let event = GameEvent::new(GameEventType::CreatureDie).about_creature(
            WorldCreatureId(0),
            7,
            [2.0, 3.0],
        );
        assert_eq!(event.subject_kind, Some(ThingFlag::Creature));
        assert_eq!(event.subject_id, 7);
        assert_eq!(event.entity, Some(GameEventEntity::Creature(WorldCreatureId(0))));
        assert_eq!(event.tile, Some((2, 3)));
        assert_eq!(event.position, Some([2.0, super::super::FLOOR_HEIGHT, 3.0]));
    }
}

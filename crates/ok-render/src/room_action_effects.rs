//! Порт `toniarts.openkeeper.view.effect.RoomActionEffects`: эффекты
//! успешных потайловых действий с комнатами.
//!
//! `ROOM_TILE_BUILT` играет эффект постройки (81) в полутора юнитах над
//! тайлом, `ROOM_SOLD` — эффект ценности золота (22) на полу, с числом
//! выручки за тайл (цифры `InGameDigit*` из `EffectElements.kwd`).
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;
use ok_game::world::{GameEvent, GameEventType, ThingFlag};

/// `MiscVariable.getValue` уровня, 0 без переменной.
fn misc_value(kwd: &KwdFile, kind: MiscType) -> f64 {
    kwd.vars
        .variables
        .get(&kind.value())
        .map_or(0.0, |variable| f64::from(variable.value))
}

/// `RoomActionEffects.BUILD_EFFECT`.
pub const BUILD_EFFECT: u16 = 81;
/// `RoomActionEffects.GOLD_VALUE_EFFECT`.
pub const GOLD_VALUE_EFFECT: u16 = 22;

/// `RoomActionEffects.Request`: эффект, высота и число для цифр золота.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoomActionEffect {
    pub effect_id: u16,
    pub height: f32,
    /// `null` в Java: обычный эффект вместо анимации цифр.
    pub gold_value: Option<i32>,
}

/// `RoomActionEffects.resolve`: только события комнат с позицией.
pub fn resolve(event: &GameEvent, kwd: &KwdFile) -> Option<RoomActionEffect> {
    if event.subject_kind != Some(ThingFlag::Room) || event.position.is_none() {
        return None;
    }
    match event.event_type {
        GameEventType::RoomTileBuilt => Some(RoomActionEffect {
            effect_id: BUILD_EFFECT,
            height: 1.5,
            gold_value: None,
        }),
        GameEventType::RoomSold => {
            // `level.getRoomById(event.subjectId)`: неизвестная комната молчит.
            let room = kwd
                .rooms
                .as_ref()
                .and_then(|rooms| rooms.get(&u8::try_from(event.subject_id).ok()?))?;
            let percentage = misc_value(kwd, MiscType::RoomSellValuePercentageOfCost);
            Some(RoomActionEffect {
                effect_id: GOLD_VALUE_EFFECT,
                height: 1.0,
                gold_value: Some((f64::from(room.cost) * (percentage / 100.0)) as i32),
            })
        }
        _ => None,
    }
}

/// `PlayerMapViewState.newEvent`: эффект события комнаты не играет в
/// тумане войны. Обычный эффект ставится в [`crate::effects::EffectSystem`],
/// цифры выручки продажи (`loadGoldValue`) рисуются по правому вектору
/// камеры. `visible` — тайл события виден игроку.
pub fn spawn_request(
    effects: &mut crate::effects::EffectSystem,
    request: &RoomActionEffect,
    position: [f32; 3],
    visible: bool,
    camera_right: [f32; 3],
) {
    if !visible {
        return;
    }
    let position = [position[0], request.height, position[2]];
    match request.gold_value {
        Some(value) => effects.spawn_gold_value(value, position, camera_right),
        None => {
            let _ = effects.spawn(request.effect_id, position, crate::effects::NEUTRAL_PLAYER_ID, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event_type: GameEventType) -> GameEvent {
        let mut event = GameEvent::new(event_type);
        event.subject_kind = Some(ThingFlag::Room);
        event.subject_id = 1;
        // `GameEvent.position` (Java): событие с местом, не только тайл.
        event.at_position([3.0, ok_game::world::FLOOR_HEIGHT, 4.0])
    }

    #[test]
    fn build_and_sell_events_resolve() {
        let mut kwd = KwdFile::default();
        let room = ok_assets::kwd::catalog::Room {
            room_id: 1,
            cost: 250,
            ..Default::default()
        };
        kwd.rooms = Some(std::collections::BTreeMap::from([(1u8, room)]));
        let variable_id = MiscType::RoomSellValuePercentageOfCost.value();
        kwd.vars.variables.insert(
            variable_id,
            ok_assets::kwd::variables::MiscVariable {
                variable_id,
                value: 50.0,
                ..Default::default()
            },
        );
        assert_eq!(
            resolve(&event(GameEventType::RoomTileBuilt), &kwd),
            Some(RoomActionEffect {
                effect_id: BUILD_EFFECT,
                height: 1.5,
                gold_value: None
            })
        );
        // (int) (250 * 0.5) = 125.
        assert_eq!(
            resolve(&event(GameEventType::RoomSold), &kwd),
            Some(RoomActionEffect {
                effect_id: GOLD_VALUE_EFFECT,
                height: 1.0,
                gold_value: Some(125)
            })
        );
        // Без позиции эффекта нет.
        let mut no_position = GameEvent::new(GameEventType::RoomTileBuilt);
        no_position.subject_kind = Some(ThingFlag::Room);
        assert_eq!(resolve(&no_position, &kwd), None);
        // Не событие комнаты.
        assert_eq!(resolve(&GameEvent::new(GameEventType::RoomSold), &kwd), None);
    }
}

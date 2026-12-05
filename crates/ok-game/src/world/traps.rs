//! Порт загрузки ловушек `TrapsController` (OpenKeeper, GPL-3.0-or-later).
//!
//! Ловушки уровня создаются из `Thing.Trap` с владельцем и компонентом
//! `Mana(-trap.getManaUsage())`, если они не blueprint (`number_of_shots != 0`)
//! и `manaUsage > 0`. Для рендера дополнительно хранятся позиция тайла,
//! blueprint и hidden (`TrapViewState`); сам `TrapController`, стрельба,
//! лечение и снятие ловушки не перенесены.

use ok_assets::kwd::catalog2::trap_flag;
use ok_assets::kwd::things::Thing;
use ok_assets::kwd::KwdFile;

use super::World;
use crate::navigation::Point;

/// Порт загруженной `Thing.Trap` (`TrapsController.loadTrap`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorldTrap {
    pub trap_id: u8,
    pub owner_id: u8,
    /// `numberOfShots != 0`: blueprint не получает `Mana`.
    pub armed: bool,
    /// `Mana(-trap.getManaUsage())`; 0 — компонента `Mana` нет.
    pub mana_generation: i32,
    /// Порт `Position`: центр тайла на полу (`WorldUtils.pointToVector3f`).
    /// `None` — координаты вещи не помещаются в тайл (вне карты).
    pub point: Option<Point>,
    /// `TrapViewState.blueprint`: `number_of_shots == 0`.
    pub blueprint: bool,
    /// `TrapViewState.hidden`: `Trap.TrapFlag.INVISIBLE`.
    pub hidden: bool,
}

impl World {
    /// Порт `TrapsController.loadTraps`/`loadTrap`/`setArmed` в части маны.
    pub(super) fn load_traps(&mut self, kwd: &KwdFile) {
        let Some(things) = &kwd.things else {
            return;
        };
        let Some(definitions) = &kwd.traps else {
            return;
        };
        for thing in things {
            let Thing::Trap(trap) = thing else {
                continue;
            };
            // `levelInfo.getPlayer(trap.getPlayerId()) == null`
            if !self.players.contains(&trap.player_id) {
                continue;
            }
            let Some(definition) = definitions.get(&trap.trap_id) else {
                continue;
            };
            // `TrapsController.loadTrap`: blueprint = `numberOfShots == 0`,
            // hidden = `TrapFlag.INVISIBLE` (ловушка видна только владельцу,
            // пока не раскрыта).
            let blueprint = trap.number_of_shots == 0;
            let armed = !blueprint;
            let point = match (u16::try_from(trap.pos_x), u16::try_from(trap.pos_y)) {
                (Ok(x), Ok(y)) => Some((x, y)),
                _ => None,
            };
            let mana_generation = if armed && definition.mana_usage > 0 {
                -i32::from(definition.mana_usage)
            } else {
                0
            };
            self.traps.push(WorldTrap {
                trap_id: trap.trap_id,
                owner_id: trap.player_id,
                armed,
                mana_generation,
                point,
                blueprint,
                hidden: definition.flags & trap_flag::INVISIBLE != 0,
            });
        }
    }
}

//! `CreatureController.addGold` и автоподбор золота на тайле существа.

use ok_assets::kwd::catalog::TileConstruction;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::{World, WorldCreatureId, WorldObject, WorldObjectId, FLOOR_HEIGHT, NEUTRAL_PLAYER_ID};
use crate::keeper::KEEPER1_ID;
use crate::movement::position_tile;
use crate::navigation::{JavaRandom, Point};

const OBJECT_GOLD_ID: u8 = 1;

impl World {
    fn loose_pile_at(&self, point: Point) -> Option<WorldObjectId> {
        self.loose_gold.get(&point)?.first().copied().filter(|id| id.0 < self.gold_lookup_limit)
    }

    pub(super) fn loose_gold_at(&self, point: Point) -> i32 {
        self.loose_pile_at(point)
            .and_then(|id| self.object(id)?.loose_gold)
            .unwrap_or_default()
    }

    pub(super) fn begin_gold_lookup_tick(&mut self) {
        // PositionSystem строит индекс до CreatureAiSystem: обновление суммы
        // видно сразу, но новые кучи попадут в поиск только со следующего такта.
        self.gold_lookup_limit = self.objects.len();
    }

    /// `CreatureController.pickUpLooseGold`, каждый такт до `stateMachine.update`.
    /// Рабочий хранителя берёт золото везде, пока не «полон» (запас
    /// `WORKER_FULL_GOLD_MARGIN`). Остальные не трогают золото в сокровищнице
    /// и казино. Вселение и `CasinoBigWinner` пока не перенесены.
    pub(super) fn pick_up_loose_gold(&mut self, kwd: &KwdFile, id: WorldCreatureId, point: Point) {
        let creature = &self.creatures[id.0];
        let free = creature.max_gold - creature.gold;
        if free <= 0 {
            return;
        }
        if !creature.worker || i16::from(creature.owner_id) < KEEPER1_ID {
            if self.keeps_gold(kwd, point) {
                return;
            }
        } else {
            let margin = self.level_variables.get(&MiscType::WorkerFullGoldMargin.value()).copied().unwrap_or(0);
            if free <= margin {
                return;
            }
        }
        let Some(pile) = self.loose_pile_at(point) else { return };
        let gold = self.objects[pile.0].as_ref().unwrap().loose_gold.unwrap();
        let taken = gold.min(free);
        self.creatures[id.0].gold += taken;
        if taken < gold {
            self.objects[pile.0].as_mut().unwrap().loose_gold = Some(gold - taken);
        } else {
            self.objects[pile.0] = None;
            let piles = self.loose_gold.get_mut(&point).unwrap();
            piles.remove(0);
            if piles.is_empty() {
                self.loose_gold.remove(&point);
            }
        }
    }

    /// Комната с хранилищем `GOLD` (кроме сердца) или `GAMBLER`: в
    /// `RoomControllerFactory` это «Treasury» и «Casino» среди обычных комнат.
    fn keeps_gold(&self, kwd: &KwdFile, point: Point) -> bool {
        let Some(room) = self.tile(point.0, point.1).and_then(|tile| tile.room_id) else {
            return false;
        };
        kwd.rooms
            .as_ref()
            .and_then(|rooms| rooms.get(&self.rooms[room as usize].room_id))
            .is_some_and(|def| {
                def.tile_construction == TileConstruction::Normal
                    && (def.name.eq_ignore_ascii_case("Treasury") || def.name.eq_ignore_ascii_case("Casino"))
            })
    }

    /// Порт `EntityController.dropLoot`: золото существа выпадает кучками на
    /// его тайле. До 1000 — одна куча, до 3000 — две, иначе три; доли равные,
    /// остаток теряется (DKII.EXE 0x48F930).
    pub(super) fn drop_loot(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        let gold = self.creatures[id.0].gold;
        if gold <= 0 {
            return;
        }
        let Some(point) = position_tile(self.creatures[id.0].pose.position) else {
            return;
        };
        let piles = if gold < 1000 { 1 } else if gold < 3000 { 2 } else { 3 };
        let each = gold / piles;
        for _ in 0..piles {
            self.push_object(WorldObject {
                object_id: OBJECT_GOLD_ID,
                owner_id: NEUTRAL_PLAYER_ID,
                position: [f32::from(point.0), FLOOR_HEIGHT, f32::from(point.1)],
                rotation: 0.0,
                additional_mesh: None,
                library_item: None,
                loose_gold: Some(each),
                health: super::object_health(kwd, OBJECT_GOLD_ID),
                damage: 0,
                regeneration: super::object_regeneration(kwd, OBJECT_GOLD_ID),
                regeneration_time: None,
            });
        }
        self.creatures[id.0].gold = 0;
    }

    pub(super) fn give_mined_gold(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        amount: i32,
        rng: &mut JavaRandom,
    ) {
        let creature = &mut self.creatures[id.0];
        let carried = amount.min(creature.max_gold - creature.gold);
        if carried > 0 {
            creature.gold += carried;
        }
        let loose = amount - carried;
        if loose <= 0 {
            return;
        }
        let Some(point) = position_tile(creature.pose.position) else { return };
        if let Some(pile) = self.loose_pile_at(point) {
            let gold = self.objects[pile.0].as_mut().unwrap().loose_gold.as_mut().unwrap();
            *gold += loose;
        } else {
            self.push_object(WorldObject {
                object_id: OBJECT_GOLD_ID,
                owner_id: NEUTRAL_PLAYER_ID,
                position: [
                    f32::from(point.0) + rng.next_float() - 0.5,
                    FLOOR_HEIGHT,
                    f32::from(point.1) + rng.next_float() - 0.5,
                ],
                rotation: 0.0,
                additional_mesh: None,
                library_item: None,
                loose_gold: Some(loose),
                health: super::object_health(kwd, OBJECT_GOLD_ID),
                damage: 0,
                regeneration: super::object_regeneration(kwd, OBJECT_GOLD_ID),
                regeneration_time: None,
            });
        }
    }
}

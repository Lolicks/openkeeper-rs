//! `CreatureController.addGold` и автоподбор золота на тайле существа.

use ok_assets::kwd::catalog::TileConstruction;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::{World, WorldCreatureId, WorldObject, WorldObjectId, FLOOR_HEIGHT, NEUTRAL_PLAYER_ID};
use crate::keeper::KEEPER1_ID;
use crate::movement::position_tile;
use crate::navigation::{JavaRandom, Point};
use crate::world::library::LibraryItem;
use super::creatures::TILE_WIDTH;

const OBJECT_GOLD_ID: u8 = 1;

/// `Player.GOOD_PLAYER_ID`.
const GOOD_PLAYER_ID: u8 = 1;

impl World {
    /// Порт `LooseObjectSystem.processTick`: свободно лежащие предметы
    /// попадают в хранилище комнаты под ними. Кучи золота уходят в
    /// Сокровищницу (`RoomGoldControl`), книги и артефакты — на полки
    /// Библиотеки (`RoomSpellBookControl`/`RoomSpecialControl`).
    pub(super) fn tick_loose_objects(&mut self, kwd: &KwdFile) {
        use std::collections::BTreeSet;
        use ok_assets::kwd::catalog::object_flag;
        use super::dig_work::{HaulPhase, HaulWork};

        let Some(definitions) = &kwd.objects else { return };
        let hauled: BTreeSet<_> = self.creatures().filter_map(|(_, creature)| match creature.haul_work {
            Some(HaulWork::FetchObject { object, phase: HaulPhase::Deliver, .. }
              | HaulWork::Crate { object, phase: HaulPhase::Deliver, .. }) => Some(object),
            _ => None,
        }).collect();
        let stored_books: BTreeSet<_> = self.libraries.values().flat_map(|s| s.stored_objects()).collect();
        let mut piles = Vec::new();
        let mut library_items = Vec::new();
        let mut foods = Vec::new();
        // One traversal of the entity set, including non-animated FOOD from
        // the map or CREATE_OBJECT. Stored/HauledBy are not loose objects.
        for (id, object) in self.objects() {
            let Some(def) = definitions.get(&object.object_id) else { continue };
            if !def.has_flag(object_flag::PLACEABLE) || hauled.contains(&id) { continue; }
            let Some(point) = position_tile([object.position[0], object.position[2]]) else { continue };
            if let Some(gold) = object.loose_gold {
                piles.push((id, point, gold));
            } else if let Some(item) = object.library_item {
                if !stored_books.contains(&id) {
                    library_items.push((id, point, item == LibraryItem::Special));
                }
            } else if def.has_flag(object_flag::OBJECT_TYPE_FOOD)
                && !self.stored_plain_food.contains_key(&id)
                && !self.chickens.get(&id).is_some_and(|chicken| chicken.stored_in.is_some())
            {
                let Some(tile) = self.tile(point.0, point.1) else { continue };
                if matches!(tile.owner_id, NEUTRAL_PLAYER_ID | GOOD_PLAYER_ID) { continue; }
                if let Some(room) = tile.room_id.filter(|room| self.hatcheries.contains_key(room)) {
                    foods.push((id, room, def.flags));
                }
            }
        }

        for (id, point, gold) in piles {
            let Some(tile) = self.tile(point.0, point.1) else { continue };
            let Some(room) = tile.room_id else { continue };
            // `roomController.hasObjectControl(GOLD) && !isFullCapacity()`
            if !self.treasuries.has_gold_control(room) || self.treasuries.is_gold_full(room) {
                continue;
            }
            let owner_id = self.rooms[room as usize].owner_id;
            // `addItem(gold, point)`: в Сокровищницу на тайле, остаток — по её
            // тайлам; хранителю-владельцу начисляется поместившееся.
            let left = self.add_gold(kwd, owner_id, Some(point), gold);
            if left == 0 {
                // `entityData.removeEntity`: убрать кучу и почистить индекс.
                self.remove_loose_object(kwd, id, point);
            } else if let Some(object) = self.objects.get_mut(id.0).and_then(Option::as_mut) {
                // `new Gold(goldLeft, gold.maxGold)`.
                object.loose_gold = Some(left);
            }
        }

        // `LooseObjectSystem`: книги/артефакты без `Stored` кладутся в
        // `RoomSpellBookControl`/`RoomSpecialControl` библиотеки под ними.
        for (id, point, object_is_special) in library_items {
            // Java LooseObjectSystem.java:104-110: на земле GOOD/NEUTRAL
            // не-золотые предметы не подбираются.
            let Some(tile) = self.tile(point.0, point.1) else { continue };
            if tile.owner_id == GOOD_PLAYER_ID || tile.owner_id == NEUTRAL_PLAYER_ID {
                continue;
            }
            let Some(room) = tile.room_id else { continue };
            // `hasObjectControl(SPELL_BOOK/SPECIAL) && !isFullCapacity()`.
            let Some(storage) = self.libraries.get(&room) else { continue };
            // `hasObjectControl(SPELL_BOOK/SPECIAL) && !isFullCapacity()`:
            // у книг и спецпредметов свои счётчики на общих полках.
            let is_special = object_is_special;
            let used = if is_special {
                storage.used_special_capacity()
            } else {
                storage.used_capacity()
            };
            if used >= storage.max_capacity() {
                continue;
            }
            self.store_library_item(room, id, Some(point));
        }
        self.store_loose_food_and_crates(kwd, &hauled, foods);
    }

    /// RoomFoodControl/RoomCrateControl are also LooseObjectSystem targets:
    /// an item on a keeper's own room tile does not require an imp to fetch it.
    fn store_loose_food_and_crates(
        &mut self, kwd: &KwdFile, hauled: &std::collections::BTreeSet<WorldObjectId>,
        foods: Vec<(WorldObjectId, u32, u32)>,
    ) {
        use ok_assets::kwd::catalog::object_flag;

        let Some(definitions) = &kwd.objects else { return };
        let find_room = |id| {
            let object = self.object(id)?;
            let flags = definitions.get(&object.object_id)?.flags;
            if flags & object_flag::PLACEABLE == 0 {
                return None;
            }
            let point = position_tile([object.position[0], object.position[2]])?;
            let tile = self.tile(point.0, point.1)?;
            if matches!(tile.owner_id, NEUTRAL_PLAYER_ID | GOOD_PLAYER_ID) {
                return None;
            }
            Some((tile.room_id?, point, flags, tile.owner_id))
        };
        let stored_crates: std::collections::BTreeSet<_> = self.workshops.values()
            .flat_map(|storage| storage.crates.iter().map(|item| item.object))
            .collect();
        let crates: Vec<_> = self.crate_components.iter().filter_map(|(&index, &component)| {
            let id = WorldObjectId(index);
            if stored_crates.contains(&id) || hauled.contains(&id) { return None; }
            let (room, tile, flags, owner) = find_room(id)?;
            // A pre-placed workshop may not yet have an entry in the Rust
            // storage map; the room itself defines whether it can take crates.
            (flags & object_flag::OBJECT_TYPE_CRATE != 0 && self.valid_manufacture_room(room, owner))
                .then_some((id, room, tile, component))
        }).collect();
        for (id, room, flags) in foods {
            let instance = &self.rooms[room as usize];
            let storage = self.hatcheries.get_mut(&room).expect("food storage");
            let capacity = if storage.max_capacity > 0 { storage.max_capacity }
                else { instance.coordinates.len() as i32 };
            if storage.used_capacity >= capacity || instance.destroyed {
                continue;
            }
            let decays = flags & object_flag::DIE_OVER_TIME_IF_NOT_IN_ROOM != 0;
            if let Some(chicken) = self.chickens.get_mut(&id) {
                chicken.stored_in = Some(room);
                if decays { chicken.decay_start = None; }
            } else {
                self.stored_plain_food.insert(id, room);
            }
            storage.used_capacity += 1;
            let object = self.objects[id.0].as_mut().expect("loose food");
            object.owner_id = instance.owner_id;
            if decays { object.decay = None; }
        }
        for (id, room, tile, component) in crates {
            self.store_workshop_crate_at(kwd, room, id, component.kind, component.type_id, Some(tile));
        }
    }

    fn remove_loose_object(&mut self, kwd: &KwdFile, id: WorldObjectId, point: Point) {
        if self.objects.get_mut(id.0).and_then(Option::take).is_some() {
            if let Some(piles) = self.loose_gold.get_mut(&point) {
                piles.retain(|candidate| *candidate != id);
                if piles.is_empty() {
                    self.loose_gold.remove(&point);
                }
            }
            self.mark_dirty(kwd, point.0, point.1);
        }
    }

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
    /// `WORKER_FULL_GOLD_MARGIN`). Остальные — и вселённый рабочий
    /// (`Possessed` в Java) — не трогают золото в сокровищнице и казино,
    /// а `CasinoBigWinner` не трогает золото вовсе.
    pub(super) fn pick_up_loose_gold(&mut self, kwd: &KwdFile, id: WorldCreatureId, point: Point) {
        let creature = &self.creatures[id.0];
        let free = creature.max_gold - creature.gold;
        if free <= 0 {
            return;
        }
        // Ручной подбор (Java остаётся в CreatureController.pickUpLooseGold).
        if !creature.worker
            || i16::from(creature.owner_id) < KEEPER1_ID
            || creature.possessed_movement.is_some()
        {
            if creature.casino_big_winner.is_some() || self.keeps_gold(kwd, point) {
                return;
            }
        } else {
            let margin = self.level_variables.get(&MiscType::WorkerFullGoldMargin.value()).copied().unwrap_or(0);
            if free <= margin {
                return;
            }
        }
        let Some(pile) = self.loose_pile_at(point) else { return };
        self.take_gold_from_pile(id, pile, point);
    }

    /// CreatureController.giveObject: a fetch task can target a specific
    /// pile, not necessarily the first one in the tile's index.
    pub(super) fn take_gold_from_pile(
        &mut self,
        id: WorldCreatureId,
        pile: WorldObjectId,
        point: Point,
    ) {
        let creature = &self.creatures[id.0];
        let free = creature.max_gold - creature.gold;
        let Some(gold) = self.object(pile).and_then(|object| object.loose_gold) else {
            return;
        };
        let taken = gold.min(free);
        if taken <= 0 {
            return;
        }
        self.creatures[id.0].gold += taken;
        let left = gold - taken;
        if left > 0 {
            self.objects[pile.0].as_mut().unwrap().loose_gold = Some(left);
        } else {
            self.objects[pile.0] = None;
            if let Some(piles) = self.loose_gold.get_mut(&point) {
                piles.retain(|&indexed| indexed != pile);
                if piles.is_empty() {
                    self.loose_gold.remove(&point);
                }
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
        // An incapacitated carrier may release the level gem before the eventual
        // death. Removing its marker makes subsequent death/cleanup idempotent.
        self.drop_attached_portal_gem(kwd, id);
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
                loose_gold_max: None,
                health: super::object_health(kwd, OBJECT_GOLD_ID),
                damage: 0,
                regeneration: super::object_regeneration(kwd, OBJECT_GOLD_ID),
                regeneration_time: None,
                decay: None,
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
            // `ObjectsController.addLooseGold`: смещение в тайле от
            // `Utils.getRandom().nextFloat(TILE_WIDTH) - TILE_WIDTH / 2`.
            // У Java здесь общий незасеянный `java.util.Random`, поэтому
            // смещение эстетическое; в порте его даёт RNG вызывающего.
            let max_gold = self.level_variable(MiscType::MaxGoldPileOutsideTreasury.value());
            self.push_object(WorldObject {
                object_id: OBJECT_GOLD_ID,
                owner_id: NEUTRAL_PLAYER_ID,
                position: [
                    f32::from(point.0) + rng.next_float() * TILE_WIDTH - TILE_WIDTH / 2.0,
                    FLOOR_HEIGHT,
                    f32::from(point.1) + rng.next_float() * TILE_WIDTH - TILE_WIDTH / 2.0,
                ],
                rotation: 0.0,
                additional_mesh: None,
                library_item: None,
                loose_gold: Some(loose),
                // `Gold(money, maxMoney)`: предел кучи вне Сокровищницы.
                loose_gold_max: Some(max_gold),
                health: super::object_health(kwd, OBJECT_GOLD_ID),
                damage: 0,
                regeneration: super::object_regeneration(kwd, OBJECT_GOLD_ID),
                regeneration_time: None,
                decay: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use ok_assets::kwd::catalog::{object_flag, room_flag, GameObject, Room, TileConstruction};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::variables::{MiscType, MiscVariable};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;

    const WIDTH: u16 = 7;
    const HEIGHT: u16 = 6;
    const FLOOR_TERRAIN: u8 = 1;
    const ROCK_TERRAIN: u8 = 3;
    const TREASURY_TERRAIN: u8 = 14;
    const OWNER: u8 = 3;
    const GOLD_PER_TILE: i32 = 100;

    /// Карта 7×6: скала по краю, пол, одна Сокровищница на (2, 1).
    fn fixture() -> KwdFile {
        let treasury = Room {
            room_id: 1,
            name: "Treasury".into(),
            terrain_id: TREASURY_TERRAIN,
            tile_construction: TileConstruction::Normal,
            flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
            ..Room::default()
        };
        let mut kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|y| {
                        (0..WIDTH).map(move |x| {
                            let edge = x == 0 || y == 0 || x == WIDTH - 1 || y == HEIGHT - 1;
                            Tile {
                                terrain_id: if edge {
                                    ROCK_TERRAIN
                                } else if (x, y) == (2, 1) {
                                    TREASURY_TERRAIN
                                } else {
                                    FLOOR_TERRAIN
                                },
                                player_id: if edge { NEUTRAL_PLAYER_ID } else { OWNER },
                                bridge: BridgeTerrainType::None,
                                unknown: 0,
                            }
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (FLOOR_TERRAIN, terrain_flag::OWNABLE),
                    (ROCK_TERRAIN, terrain_flag::SOLID),
                    (TREASURY_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .map(|(terrain_id, flags)| (terrain_id, Terrain { terrain_id, flags, ..Terrain::default() }))
                .into(),
            ),
            rooms: Some([(1, treasury.clone())].into()),
            rooms_by_terrain_id: Some([(TREASURY_TERRAIN, treasury)].into()),
            objects: Some(
                [(OBJECT_GOLD_ID, object_flag::OBJECT_TYPE_GOLD | object_flag::PLACEABLE)]
                    .map(|(object_id, flags)| {
                        (object_id, GameObject { object_id, width: 0.0, flags, ..GameObject::default() })
                    })
                    .into(),
            ),
            ..KwdFile::default()
        };
        let id = MiscType::MaxGoldPerTreasuryTile.value();
        kwd.vars.variables.insert(
            id,
            MiscVariable { variable_id: id, value: GOLD_PER_TILE as f32, ..MiscVariable::default() },
        );
        kwd
    }

    fn world(kwd: &KwdFile) -> World {
        World::new(kwd, &[OWNER]).expect("world")
    }

    fn spawn_gold(world: &mut World, x: u16, y: u16, amount: i32) -> WorldObjectId {
        world.push_object(WorldObject {
            object_id: OBJECT_GOLD_ID,
            owner_id: NEUTRAL_PLAYER_ID,
            position: [f32::from(x), FLOOR_HEIGHT, f32::from(y)],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: Some(amount),
            loose_gold_max: None,
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        })
    }

    fn treasury_room(world: &World) -> u32 {
        world.tile(2, 1).unwrap().room_id.expect("treasury room")
    }

    fn loose_piles(world: &World) -> Vec<(Point, i32)> {
        world
            .objects()
            .filter_map(|(_, object)| {
                let gold = object.loose_gold?;
                let point = position_tile([object.position[0], object.position[2]])?;
                Some((point, gold))
            })
            .collect()
    }

    /// `LooseObjectSystem.java:118-128`: куча на Сокровищнице поглощается,
    /// хранителю начисляется ровно поместившееся, объект исчезает.
    #[test]
    fn gold_pile_on_treasury_is_absorbed_and_credited() {
        let kwd = fixture();
        let mut world = world(&kwd);
        let room = treasury_room(&world);
        spawn_gold(&mut world, 2, 1, 50);

        world.tick_loose_objects(&kwd);

        assert!(loose_piles(&world).is_empty());
        assert_eq!(world.treasury(room).unwrap().used_capacity(), 50);
        assert_eq!(world.keeper(OWNER).unwrap().gold(), 50);
    }

    #[test]
    fn nonplaceable_gold_is_not_absorbed() {
        let mut kwd = fixture();
        kwd.objects.as_mut().unwrap().get_mut(&OBJECT_GOLD_ID).unwrap().flags &= !object_flag::PLACEABLE;
        let mut world = world(&kwd);
        spawn_gold(&mut world, 2, 1, 50);
        world.tick_loose_objects(&kwd);
        assert_eq!(loose_piles(&world), vec![((2, 1), 50)]);
        assert_eq!(world.keeper(OWNER).unwrap().gold(), 0);
    }

    /// `isFullCapacity`: на полной Сокровищнице куча остаётся лежать.
    #[test]
    fn gold_pile_stays_when_treasury_is_full() {
        let kwd = fixture();
        let mut world = world(&kwd);
        let room = treasury_room(&world);
        let left = world.add_gold(&kwd, OWNER, None, GOLD_PER_TILE);
        assert_eq!(left, 0);
        spawn_gold(&mut world, 2, 1, 40);

        world.tick_loose_objects(&kwd);

        assert_eq!(loose_piles(&world), vec![((2, 1), 40)]);
        assert_eq!(world.treasury(room).unwrap().used_capacity(), GOLD_PER_TILE);
        assert_eq!(world.keeper(OWNER).unwrap().gold(), GOLD_PER_TILE);
    }

    /// Если поместилось только часть, остаток остаётся в куче (`Gold(goldLeft)`).
    #[test]
    fn gold_pile_keeps_leftover_when_treasury_has_little_space() {
        let kwd = fixture();
        let mut world = world(&kwd);
        let room = treasury_room(&world);
        world.add_gold(&kwd, OWNER, None, 80);
        spawn_gold(&mut world, 2, 1, 50);

        world.tick_loose_objects(&kwd);

        assert_eq!(loose_piles(&world), vec![((2, 1), 30)]);
        assert_eq!(world.treasury(room).unwrap().used_capacity(), GOLD_PER_TILE);
        assert_eq!(world.keeper(OWNER).unwrap().gold(), GOLD_PER_TILE);
    }

    /// На обычном полу (вне комнаты) `roomController == null` — не трогаем.
    #[test]
    fn gold_pile_on_plain_floor_is_ignored() {
        let kwd = fixture();
        let mut world = world(&kwd);
        let room = treasury_room(&world);
        spawn_gold(&mut world, 2, 3, 30);

        world.tick_loose_objects(&kwd);

        assert_eq!(loose_piles(&world), vec![((2, 3), 30)]);
        assert_eq!(world.treasury(room).unwrap().used_capacity(), 0);
        assert_eq!(world.keeper(OWNER).unwrap().gold(), 0);
    }

    /// M8: `addLooseGold(x, y, gold, maxGold)` не сливается с лежащей кучей:
    /// сумма режется на новые кучи по `max_gold`.
    #[test]
    fn new_piles_split_by_max_without_merging() {
        let kwd = fixture();
        let mut world = world(&kwd);
        spawn_gold(&mut world, 2, 3, 40);

        world.add_loose_gold_pile_new((2, 3), 250, 100);

        let mut amounts: Vec<i32> = loose_piles(&world)
            .into_iter()
            .filter(|&(point, _)| point == (2, 3))
            .map(|(_, amount)| amount)
            .collect();
        amounts.sort_unstable();
        assert_eq!(amounts, vec![40, 50, 100, 100]);
    }

    /// L2: вселённый рабочий (`Possessed`) золото Сокровищницы не берёт
    /// (как не-рабочий в Java); поиск кучи — снимок индекса позиций
    /// начала такта (`begin_gold_lookup_tick`).
    #[test]
    fn possessed_worker_leaves_treasury_gold_alone() {
        use ok_assets::kwd::creatures::{Creature, CreatureAttributes};

        let mut kwd = fixture();
        kwd.creatures = Some(
            [(
                1,
                Creature {
                    creature_id: 1,
                    attributes: CreatureAttributes {
                        width: 0.75,
                        hp: 100,
                        ..CreatureAttributes::default()
                    },
                    ..Creature::default()
                },
            )]
            .into(),
        );
        let mut world = world(&kwd);
        let id = world.spawn_creature(&kwd, 1, OWNER, [2.0, 1.0], 1, crate::world::SpawnKind::Place).expect("spawn");
        world.creatures[id.0].worker = true;
        world.creatures[id.0].max_gold = 1000;
        spawn_gold(&mut world, 2, 1, 40);
        world.begin_gold_lookup_tick();

        // Обычный рабочий подбирает даже в Сокровищнице.
        world.pick_up_loose_gold(&kwd, id, (2, 1));
        assert_eq!(world.creatures[id.0].gold, 40);

        // Вселённый — нет: ветка не-рабочего (`Possessed` в Java).
        spawn_gold(&mut world, 2, 1, 40);
        world.begin_gold_lookup_tick();
        world.creatures[id.0].gold = 0;
        assert!(world.set_possessed_movement(id, [0.0, 0.0], 0.0, 100.0));
        world.pick_up_loose_gold(&kwd, id, (2, 1));
        assert_eq!(world.creatures[id.0].gold, 0);
        assert_eq!(loose_piles(&world), vec![((2, 1), 40)]);
    }

    /// Java `pickUpLooseGold`: рабочий хранителя, уже считающийся полным
    /// (`gold >= maxGold - WORKER_FULL_GOLD_MARGIN`), золото больше не
    /// берёт; не достигший границы — добирает до `maxGold`, остаток кучи
    /// остаётся лежать (`giveObject`).
    #[test]
    fn worker_picks_up_loose_gold_only_until_full_margin() {
        use ok_assets::kwd::creatures::{Creature, CreatureAttributes};

        let mut kwd = fixture();
        let margin_id = MiscType::WorkerFullGoldMargin.value();
        kwd.vars.variables.insert(
            margin_id,
            MiscVariable { variable_id: margin_id, value: 340.0, ..MiscVariable::default() },
        );
        kwd.creatures = Some(
            [(
                1,
                Creature {
                    creature_id: 1,
                    attributes: CreatureAttributes {
                        width: 0.75,
                        hp: 100,
                        ..CreatureAttributes::default()
                    },
                    ..Creature::default()
                },
            )]
            .into(),
        );
        let mut world = world(&kwd);
        let id = world.spawn_creature(&kwd, 1, OWNER, [2.0, 1.0], 1, crate::world::SpawnKind::Place).expect("spawn");
        world.creatures[id.0].worker = true;
        world.creatures[id.0].max_gold = 1000;
        spawn_gold(&mut world, 2, 1, 500);
        world.begin_gold_lookup_tick();

        // Свободного места 300 ≤ запаса 340: рабочий «полон» — не берёт.
        world.creatures[id.0].gold = 700;
        world.pick_up_loose_gold(&kwd, id, (2, 1));
        assert_eq!(world.creatures[id.0].gold, 700);
        assert_eq!(loose_piles(&world), vec![((2, 1), 500)]);

        // Свободного места 400 > 340: добирает до предела, остаток в куче.
        world.creatures[id.0].gold = 600;
        world.pick_up_loose_gold(&kwd, id, (2, 1));
        assert_eq!(world.creatures[id.0].gold, 1000);
        assert_eq!(loose_piles(&world), vec![((2, 1), 100)]);
    }
}

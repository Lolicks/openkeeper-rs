//! Связь `GameController.setupPlayers`, `Research.executeTask` и
//! `PlayerSpellbookSystem` в мире без ECS.
//!
//! Оригинал: Copyright (C) 2014-2019 OpenKeeper, GPL-3.0-or-later.

use std::collections::{BTreeMap, HashSet};

use ok_assets::kwd::catalog::room_flag;
use ok_assets::kwd::variables::{AvailabilityType, AvailabilityValue, ResearchOrder};
use ok_assets::kwd::KwdFile;

use super::library::{LibraryItem, OBJECT_SPELL_BOOK_ID};
use super::{World, WorldObject, WorldObjectId, FLOOR_HEIGHT};
use crate::keeper::{Keeper, GOOD_PLAYER_ID, NEUTRAL_PLAYER_ID};
use crate::player_research::PlayerResearchControl;
use crate::researchable::{ResearchableEntity, ResearchableType};

struct ResearchPlayer {
    keeper: Keeper,
    control: Option<PlayerResearchControl>,
    owned_only_rooms: HashSet<u8>,
}

#[derive(Clone, Copy)]
struct StoredBook {
    owner_id: u8,
    kind: ResearchableType,
    id: i16,
}

pub(super) struct WorldResearch {
    order: Vec<ResearchOrder>,
    players: BTreeMap<u8, ResearchPlayer>,
    observed_books: BTreeMap<WorldObjectId, StoredBook>,
}

impl WorldResearch {
    pub(super) fn new(kwd: &KwdFile, player_ids: &[u8]) -> Self {
        let order = kwd.vars.research_order.clone();
        let mut players = BTreeMap::new();
        for &id in player_ids {
            let keeper = kwd
                .players
                .as_ref()
                .and_then(|players| players.get(&id))
                .map_or_else(
                    || Keeper::with_ai(false, i16::from(id)),
                    Keeper::from_player,
                );
            let control = (!matches!(keeper.id(), GOOD_PLAYER_ID | NEUTRAL_PLAYER_ID))
                .then(PlayerResearchControl::new);
            let mut player = ResearchPlayer {
                keeper,
                control,
                owned_only_rooms: HashSet::new(),
            };

            // Java `GameController.setupPlayers`: заклинания обходятся в
            // порядке `getKeeperSpells()` (`orderInEditor`).
            for spell in kwd.get_keeper_spells() {
                if spell.bonus_r_time != 0 {
                    set_available(
                        &mut player.keeper,
                        ResearchableType::Spell,
                        spell.keeper_spell_id,
                        true,
                        false,
                    );
                }
            }

            for record in &kwd.vars.availabilities {
                if record.player_id != 0 && record.player_id != u16::from(id) {
                    continue;
                }
                let Some(kind) = record.availability_type() else {
                    continue;
                };
                let type_id = if kind == AvailabilityType::Spell {
                    record.type_id
                } else {
                    i32::from(record.type_id as i16) // GameController приводит остальные id к short.
                };
                let Ok(type_id) = u8::try_from(type_id) else {
                    continue;
                };
                // `GameController.setAvailability` (CREATURE):
                // `PlayerCreatureControl.setTypeAvailable` ведёт список
                // `Keeper.availableCreatures` (`typesAvailable` порталов).
                if kind == AvailabilityType::Creature {
                    let creature_available = matches!(
                        record.availability_value(),
                        Some(AvailabilityValue::Available | AvailabilityValue::Researchable)
                    );
                    let creatures = player.keeper.available_creatures_mut();
                    let creature_id = record.type_id as i16;
                    if creature_available {
                        if !creatures.contains(&creature_id) {
                            // `setTypeAvailable`: список сортируется по
                            // `Creature.compareTo` (`orderInEditor`), не по id.
                            let editor_order = |id: i16| {
                                kwd.creatures
                                    .as_ref()
                                    .and_then(|defs| defs.get(&id))
                                    .map_or(u8::MAX, |def| def.order_in_editor)
                            };
                            let new_order = editor_order(creature_id);
                            let index = creatures
                                .iter()
                                .position(|&existing| editor_order(existing) > new_order)
                                .unwrap_or(creatures.len());
                            creatures.insert(index, creature_id);
                        }
                    } else {
                        creatures.retain(|&existing| existing != creature_id);
                    }
                    continue;
                }
                let kind = match kind {
                    AvailabilityType::Room
                        if kwd
                            .rooms
                            .as_ref()
                            .and_then(|rooms| rooms.get(&type_id))
                            .is_some_and(|room| room.has_flag(room_flag::BUILDABLE)) =>
                    {
                        ResearchableType::Room
                    }
                    AvailabilityType::Door
                        if kwd
                            .doors
                            .as_ref()
                            .is_some_and(|doors| doors.contains_key(&type_id)) =>
                    {
                        ResearchableType::Door
                    }
                    AvailabilityType::Trap
                        if kwd
                            .traps
                            .as_ref()
                            .is_some_and(|traps| traps.contains_key(&type_id)) =>
                    {
                        ResearchableType::Trap
                    }
                    AvailabilityType::Spell
                        if kwd
                            .keeper_spells
                            .as_ref()
                            .is_some_and(|spells| spells.contains_key(&type_id)) =>
                    {
                        ResearchableType::Spell
                    }
                    _ => continue,
                };
                let value = record.availability_value();
                let owned_only = kind == ResearchableType::Room
                    && value == Some(AvailabilityValue::UnavailableRoom);
                if kind == ResearchableType::Room {
                    if owned_only {
                        player.owned_only_rooms.insert(type_id);
                    } else {
                        player.owned_only_rooms.remove(&type_id);
                    }
                }
                set_available(
                    &mut player.keeper,
                    kind,
                    type_id,
                    matches!(
                        value,
                        Some(AvailabilityValue::Available | AvailabilityValue::Researchable)
                    ),
                    owned_only || value == Some(AvailabilityValue::Available),
                );
            }

            if let Some(control) = &player.control {
                control.initialize(&mut player.keeper, &order);
            }
            players.insert(id, player);
        }
        // `GameController.setupPlayers` (`GameController.java:213-218`):
        // союзы из переменных уровня выставляются в обе стороны
        // (`createAlliance` проверяет наличие каждого хранителя).
        for alliance in &kwd.vars.player_alliances {
            let (Ok(one), Ok(two)) = (
                u8::try_from(alliance.player_id_one),
                u8::try_from(alliance.player_id_two),
            ) else {
                continue;
            };
            if let Some(player) = players.get_mut(&one) {
                player.keeper.create_alliance(i16::from(two));
            }
            if let Some(player) = players.get_mut(&two) {
                player.keeper.create_alliance(i16::from(one));
            }
        }
        Self {
            order,
            players,
            observed_books: BTreeMap::new(),
        }
    }

    /// Java PlayerRoomControl.setTypeAvailable replaces the ownership rule.
    fn set_room_availability_by_script(&mut self, owner_id: u8, room_id: u8, available: bool) {
        if let Some(player) = self.players.get_mut(&owner_id) {
            player.owned_only_rooms.remove(&room_id);
            set_available(&mut player.keeper, ResearchableType::Room, room_id, available, available);
        }
    }

    pub(super) fn set_room_owned(&mut self, owner_id: u8, room_id: u8, owned: bool) {
        if let Some(player) = self.players.get_mut(&owner_id) {
            if player.owned_only_rooms.contains(&room_id) {
                set_available(
                    &mut player.keeper,
                    ResearchableType::Room,
                    room_id,
                    owned,
                    true,
                );
            }
        }
    }

    fn apply_book_changes(&mut self, current: BTreeMap<WorldObjectId, StoredBook>) {
        let previous = std::mem::replace(&mut self.observed_books, current);
        let current = &self.observed_books;

        // EntitySet: сначала исчезнувшие записи, затем новые, затем смена хозяина.
        for (id, &book) in &previous {
            if !current.contains_key(id) {
                apply_result(&mut self.players, book, false);
            }
        }
        for (id, &book) in current {
            if !previous.contains_key(id) {
                apply_result(&mut self.players, book, true);
            }
        }
        for (id, &book) in current {
            if let Some(&old) = previous.get(id) {
                if old.owner_id != book.owner_id {
                    apply_result(&mut self.players, book, true);
                    apply_result(&mut self.players, old, false);
                }
            }
        }
    }
}

fn set_available(
    keeper: &mut Keeper,
    kind: ResearchableType,
    id: u8,
    available: bool,
    discovered: bool,
) {
    let id = i16::from(id);
    if let Some(entry) = keeper.available_researchable_mut(kind, id) {
        entry.set_discovered(discovered);
        if !available {
            keeper.remove_available_researchable(kind, id);
        }
    } else if available {
        let entry = if kind == ResearchableType::Spell {
            ResearchableEntity::player_spell(id, discovered)
        } else {
            ResearchableEntity::with_discovered(id, discovered, kind)
        };
        keeper.add_available_researchable(entry);
    }
}

fn apply_result(players: &mut BTreeMap<u8, ResearchPlayer>, book: StoredBook, added: bool) {
    let Some(player) = players
        .get_mut(&book.owner_id)
        .filter(|player| player.control.is_some())
    else {
        return;
    };
    let Some(entry) = player.keeper.available_researchable_mut(book.kind, book.id) else {
        return;
    };
    if book.kind == ResearchableType::Spell {
        if added && entry.is_discovered() {
            entry.set_upgraded(true);
            return;
        } else if !added && entry.is_upgraded() {
            entry.set_upgraded(false);
            return;
        }
    }
    entry.set_discovered(added);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResearchTick {
    InvalidLibrary,
    NoTarget,
    Progress,
    WaitingForShelf,
    Stored(WorldObjectId),
}

impl WorldResearch {
    /// Хранитель игрока для изменения его золота.
    pub(super) fn keeper_mut(&mut self, player_id: u8) -> Option<&mut Keeper> {
        self.players.get_mut(&player_id).map(|player| &mut player.keeper)
    }
}

impl World {
    pub fn keeper(&self, player_id: u8) -> Option<&Keeper> {
        self.research
            .players
            .get(&player_id)
            .map(|player| &player.keeper)
    }

    /// Изменяемый хранитель игрока (действия триггеров `MAKE`).
    pub fn keeper_mut(&mut self, player_id: u8) -> Option<&mut Keeper> {
        self.research.keeper_mut(player_id)
    }

    pub(crate) fn set_room_availability_by_script(
        &mut self, player_id: u8, room_id: u8, available: bool,
    ) {
        self.research.set_room_availability_by_script(player_id, room_id, available);
    }

    /// Console and scripted room unlocks share Java's explicit availability
    /// path: future ownership changes must not undo the unlock.
    pub(crate) fn unlock_researchable_for_debug(
        &mut self, player: u8, kind: ResearchableType, id: u8,
    ) {
        if kind == ResearchableType::Room {
            self.set_room_availability_by_script(player, id, true);
        } else if let Some(keeper) = self.keeper_mut(player) {
            set_available(keeper, kind, id, true, true);
        }
    }

    pub fn research_target_cost(&self, player_id: u8) -> Option<i32> {
        let target = self.keeper(player_id)?.current_research()?;
        Some(PlayerResearchControl::get_research_points(
            &self.research.order,
            target,
        ))
    }

    /// Один `Research.executeTask` с уже вычисленными очками существа.
    /// Не назначает задачи и не обновляет эффекты книг.
    pub fn tick_library_research(
        &mut self,
        task_location: (u16, u16),
        player_id: u8,
        points: i32,
    ) -> ResearchTick {
        let (x, y) = task_location;
        let Some(room_index) = self.tile(x, y).and_then(|tile| tile.room_id) else {
            return ResearchTick::InvalidLibrary;
        };
        let room = &self.rooms[room_index as usize];
        if room.destroyed || room.owner_id != player_id {
            return ResearchTick::InvalidLibrary;
        }
        let Some(storage) = self.libraries.get_mut(&room_index) else {
            return ResearchTick::InvalidLibrary;
        };
        let Some(player) = self.research.players.get_mut(&player_id) else {
            return ResearchTick::NoTarget;
        };
        let Some(control) = &player.control else {
            return ResearchTick::NoTarget;
        };
        if !control.is_anything_to_research(&player.keeper) {
            return ResearchTick::NoTarget;
        }
        let order = &self.research.order;
        let Some(result) = control.research(&mut player.keeper, order, points) else {
            return ResearchTick::Progress;
        };
        let position = [f32::from(x), FLOOR_HEIGHT + 1.0, f32::from(y)];
        let Some(shelf) = storage.find_shelf(position, None) else {
            return ResearchTick::WaitingForShelf;
        };
        let id = WorldObjectId(self.objects.len());
        self.objects.push(Some(WorldObject {
            object_id: OBJECT_SPELL_BOOK_ID,
            owner_id: 0,
            position,
            rotation: 0.0,
            additional_mesh: None,
            loose_gold: None,
            loose_gold_max: None,
            // Каталога под рукой нет; у книги заклинаний `hp` в оригинале 0.
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
            library_item: Some(LibraryItem::SpellBook {
                kind: result
                    .researchable_type()
                    .expect("research target has a type"),
                id: result.id(),
            }),
        }));
        storage.place(shelf, id, player_id, &mut self.objects);
        control.complete_research(&mut player.keeper, order);
        ResearchTick::Stored(id)
    }

    /// Отдельная фаза `PlayerSpellbookSystem`: учитывает итоговое состояние
    /// хранилищ, а не каждую операцию над книгой между двумя тактами.
    pub fn tick_stored_books(&mut self) {
        let current = self
            .libraries
            .values()
            .flat_map(|storage| storage.stored_objects())
            .filter_map(|object_id| {
                let object = self.object(object_id)?;
                let LibraryItem::SpellBook { kind, id } = object.library_item? else {
                    return None;
                };
                Some((
                    object_id,
                    StoredBook {
                        owner_id: object.owner_id,
                        kind,
                        id,
                    },
                ))
            })
            .collect();
        self.research.apply_book_changes(current);
    }
}

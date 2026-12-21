//! Порт `MapTileEffectTracker`: запоминает последнее отрисованное состояние
//! тайла, чтобы одноразовые эффекты переходов (постройка, разрушение,
//! захват комнаты) игрались ровно один раз.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::KwdFile;
use ok_game::world::World;

/// `MapTileEffectTracker.ROOM_CLAIM_EFFECT_ID`: вспышка захвата комнаты.
pub const ROOM_CLAIM_EFFECT_ID: u16 = 8;

/// Эффект перехода тайла: id эффекта, позиция (плоская) и владелец цвета.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileEffect {
    pub effect_id: u16,
    pub x: u16,
    pub y: u16,
    /// Владелец для окраски эффекта.
    pub owner_id: u8,
}

/// Build cues from the producing worker phase rather than the newest
/// (possibly several phases newer) tile image. Order matches the batch.
pub fn from_changes(kwd: &KwdFile, changes: &[ok_game::map_scene_snapshot::MapTileChange]) -> Vec<TileEffect> {
    changes.iter().filter_map(|c| {
        let old = kwd.terrain_tiles.as_ref()?.get(&c.old_terrain)?;
        let neutral = ok_game::world::NEUTRAL_PLAYER_ID;
        let (effect_id, owner_id) = if c.terrain != c.old_terrain {
            if c.terrain == old.max_health_type_terrain_id { (old.max_health_effect_id, c.owner) }
            else if c.terrain == old.destroyed_type_terrain_id { (old.destroyed_effect_id, neutral) }
            else { return None; }
        } else if c.owner != c.old_owner && c.owner != 0 && c.owner != neutral
            && old.has_flag(terrain_flag::ROOM) && c.explored
        {
            (ROOM_CLAIM_EFFECT_ID, c.owner)
        } else { return None; };
        Some(TileEffect { effect_id, x: c.tile.0, y: c.tile.1, owner_id })
    }).collect()
}

/// Снимок террейна и владельцев тайлов до первого кадра.
pub struct MapTileEffectTracker {
    terrain_ids: Vec<u8>,
    owners: Vec<u8>,
    width: usize,
}

impl MapTileEffectTracker {
    /// Снимок текущего мира: загрузка уровня не повторяет захваты уже
    /// принадлежащих комнат.
    pub fn new(world: &World) -> Self {
        Self {
            terrain_ids: world.tiles.iter().map(|tile| tile.terrain_id).collect(),
            owners: world.tiles.iter().map(|tile| tile.owner_id).collect(),
            width: world.width as usize,
        }
    }

    /// `update(points)`: эффекты переходов для изменившихся тайлов.
    ///
    /// - смена террейна на `maxHealthTypeTerrainId` прежнего — эффект
    ///   `max_health_effect_id` владельца;
    /// - смена на `destroyedTypeTerrainId` — эффект `destroyed_effect_id`
    ///   нейтрального игрока;
    /// - смена владельца комнаты у исследованного тайла (не 0 и не
    ///   нейтральный) — вспышка захвата цветом нового хранителя.
    pub fn update(
        &mut self,
        world: &World,
        kwd: &KwdFile,
        points: &[(u16, u16)],
    ) -> Vec<TileEffect> {
        let mut effects = Vec::new();
        for &(x, y) in points {
            let Some(tile) = world.tile(x, y) else {
                continue;
            };
            let index = y as usize * self.width + x as usize;
            let (Some(&old_terrain), Some(&old_owner)) =
                (self.terrain_ids.get(index), self.owners.get(index))
            else {
                continue;
            };
            self.terrain_ids[index] = tile.terrain_id;
            self.owners[index] = tile.owner_id;
            let Some(old_definition) = kwd
                .terrain_tiles
                .as_ref()
                .and_then(|tiles| tiles.get(&old_terrain))
            else {
                continue;
            };
            if tile.terrain_id != old_terrain {
                if tile.terrain_id == old_definition.max_health_type_terrain_id {
                    effects.push(TileEffect {
                        effect_id: old_definition.max_health_effect_id,
                        x,
                        y,
                        owner_id: tile.owner_id,
                    });
                } else if tile.terrain_id == old_definition.destroyed_type_terrain_id {
                    effects.push(TileEffect {
                        effect_id: old_definition.destroyed_effect_id,
                        x,
                        y,
                        owner_id: ok_game::world::NEUTRAL_PLAYER_ID,
                    });
                }
            } else if tile.owner_id != old_owner
                && tile.owner_id != 0
                && tile.owner_id != ok_game::world::NEUTRAL_PLAYER_ID
                && old_definition.has_flag(terrain_flag::ROOM)
                && world.is_explored(x, y)
            {
                effects.push(TileEffect {
                    effect_id: ROOM_CLAIM_EFFECT_ID,
                    x,
                    y,
                    owner_id: tile.owner_id,
                });
            }
        }
        effects
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terrain(
        id: u8,
        flags: u32,
        max_health_type: u8,
        max_effect: u16,
        destroyed_type: u8,
        destroyed_effect: u16,
    ) -> ok_assets::kwd::terrain::Terrain {
        ok_assets::kwd::terrain::Terrain {
            terrain_id: id,
            flags,
            max_health_type_terrain_id: max_health_type,
            max_health_effect_id: max_effect,
            destroyed_type_terrain_id: destroyed_type,
            destroyed_effect_id: destroyed_effect,
            ..ok_assets::kwd::terrain::Terrain::default()
        }
    }

    #[test]
    fn transitions_spawn_once() {
        let kwd = KwdFile {
            map: Some(ok_assets::kwd::GameMap {
                width: 2,
                height: 1,
                tiles: vec![
                    ok_assets::kwd::Tile { terrain_id: 1, player_id: 3, bridge: ok_assets::kwd::BridgeTerrainType::None, unknown: 0 },
                    ok_assets::kwd::Tile { terrain_id: 1, player_id: 3, bridge: ok_assets::kwd::BridgeTerrainType::None, unknown: 0 },
                ],
            }),
            terrain_tiles: Some(
                [
                    (
                        1,
                        // Настоящие комнаты OWNABLE: иначе `World::new`
                        // делает тайлы нейтральными.
                        terrain(
                            1,
                            terrain_flag::ROOM | terrain_flag::OWNABLE,
                            2,
                            50,
                            3,
                            60,
                        ),
                    ),
                    // Целевой террейн тоже ownable: смена типа сохраняет
                    // владельца тайла.
                    (2, terrain(2, terrain_flag::OWNABLE, 0, 0, 0, 0)),
                    (3, terrain(3, terrain_flag::OWNABLE, 0, 0, 0, 0)),
                ]
                .into_iter()
                .collect(),
            ),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[3]).unwrap();
        let mut tracker = MapTileEffectTracker::new(&world);
        // Смена на maxHealthType: эффект постройки.
        world.tile_mut(0, 0).unwrap().terrain_id = 2;
        let effects = tracker.update(&world, &kwd, &[(0, 0)]);
        assert_eq!(
            effects,
            vec![TileEffect {
                effect_id: 50,
                x: 0,
                y: 0,
                owner_id: 3
            }]
        );
        // Повтор того же тайла без изменений эффектов не даёт.
        assert!(tracker.update(&world, &kwd, &[(0, 0)]).is_empty());
        // Смена на destroyedType: эффект разрушения нейтральным цветом.
        world.tile_mut(1, 0).unwrap().terrain_id = 3;
        let effects = tracker.update(&world, &kwd, &[(1, 0)]);
        assert_eq!(effects[0].effect_id, 60);
        assert_eq!(effects[0].owner_id, ok_game::world::NEUTRAL_PLAYER_ID);
    }
}

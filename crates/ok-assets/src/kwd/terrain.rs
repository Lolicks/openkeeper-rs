//! Порт `Terrain` (`toniarts.openkeeper.tools.convert.map.Terrain`):
//! каталог Terrain.kwd + `TerrainFlag`.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.
#![allow(clippy::field_reassign_with_default)]

use super::art::{read_art_resource, read_color, ArtResource, Color, Light};
use super::{check_offset, KwdError, KwdHeader};
use crate::bytes::{java_trim, ByteReader};

/// Порт `Terrain.TerrainFlag` — битовые значения.
pub mod terrain_flag {
    pub const SOLID: u32 = 0x0000_0001;
    pub const IMPENETRABLE: u32 = 0x0000_0002;
    pub const OWNABLE: u32 = 0x0000_0004;
    pub const TAGGABLE: u32 = 0x0000_0008;
    pub const ROOM: u32 = 0x0000_0010;
    pub const ATTACKABLE: u32 = 0x0000_0020;
    pub const TORCH: u32 = 0x0000_0040;
    pub const WATER: u32 = 0x0000_0080;
    pub const LAVA: u32 = 0x0000_0100;
    pub const ALWAYS_EXPLORED: u32 = 0x0000_0200;
    pub const PLAYER_COLOURED_PATH: u32 = 0x0000_0400;
    pub const PLAYER_COLOURED_WALL: u32 = 0x0000_0800;
    pub const CONSTRUCTION_TYPE_WATER: u32 = 0x0000_1000;
    pub const CONSTRUCTION_TYPE_QUAD: u32 = 0x0000_2000;
    pub const UNEXPLORE_IF_DUG_BY_ANOTHER_PLAYER: u32 = 0x0000_4000;
    pub const FILL_INABLE: u32 = 0x0000_8000;
    pub const ALLOW_ROOM_WALLS: u32 = 0x0001_0000;
    pub const DECAY: u32 = 0x0002_0000;
    pub const RANDOM_TEXTURE: u32 = 0x0004_0000;
    pub const TERRAIN_COLOR_RED: u32 = 0x0008_0000;
    pub const TERRAIN_COLOR_GREEN: u32 = 0x0010_0000;
    pub const TERRAIN_COLOR_BLUE: u32 = 0x0020_0000;
    pub const DWARF_CAN_DIG_THROUGH: u32 = 0x0080_0000;
    pub const REVEAL_THROUGH_FOG_OF_WAR: u32 = 0x0100_0000;
    pub const AMBIENT_COLOR_RED: u32 = 0x0200_0000;
    pub const AMBIENT_COLOR_GREEN: u32 = 0x0400_0000;
    pub const AMBIENT_COLOR_BLUE: u32 = 0x0800_0000;
    pub const TERRAIN_LIGHT: u32 = 0x1000_0000;
    pub const AMBIENT_LIGHT: u32 = 0x2000_0000;

    /// Объединение объявленных битов (Java `parseFlagValue` отбрасывает
    /// необъявленные биты).
    pub const MASK: u32 = SOLID
        | IMPENETRABLE
        | OWNABLE
        | TAGGABLE
        | ROOM
        | ATTACKABLE
        | TORCH
        | WATER
        | LAVA
        | ALWAYS_EXPLORED
        | PLAYER_COLOURED_PATH
        | PLAYER_COLOURED_WALL
        | CONSTRUCTION_TYPE_WATER
        | CONSTRUCTION_TYPE_QUAD
        | UNEXPLORE_IF_DUG_BY_ANOTHER_PLAYER
        | FILL_INABLE
        | ALLOW_ROOM_WALLS
        | DECAY
        | RANDOM_TEXTURE
        | TERRAIN_COLOR_RED
        | TERRAIN_COLOR_GREEN
        | TERRAIN_COLOR_BLUE
        | DWARF_CAN_DIG_THROUGH
        | REVEAL_THROUGH_FOG_OF_WAR
        | AMBIENT_COLOR_RED
        | AMBIENT_COLOR_GREEN
        | AMBIENT_COLOR_BLUE
        | TERRAIN_LIGHT
        | AMBIENT_LIGHT;
}

/// Порт `Terrain` (запись 552 байта, см. C-структуру в оригинале).
#[derive(Debug, Clone, Default)]
pub struct Terrain {
    pub name: String,
    pub complete_resource: Option<ArtResource>,   // 0x20
    pub side_resource: Option<ArtResource>,       // 0x74
    pub top_resource: Option<ArtResource>,        // 0xc8
    pub tagged_top_resource: Option<ArtResource>, // 0x11c
    pub slab_light: Light,                        // 0x170 (в данных всегда нули)
    pub depth: f32,                               // 0x188
    pub light_height: f32,                        // 0x18c
    pub flags: u32,                               // 0x190
    pub damage: u16,                              // 0x194
    /// Иконка в Data\editor\Graphics\TerrainIcons.bmp
    pub editor_texture_id: u16, // 0x196
    pub unk198: u16,                              // 0x198
    pub gold_value: u16,                          // 0x19a
    pub mana_gain: u16,                           // 0x19c
    pub max_mana_gain: u16,                       // 0x19e
    pub tooltip_string_id: u16,                   // 0x1a0
    pub name_string_id: u16,                      // 0x1a2
    pub max_health_effect_id: u16,                // 0x1a4
    pub destroyed_effect_id: u16,                 // 0x1a6
    pub general_description_string_id: u16,       // 0x1a8
    pub strength_string_id: u16,                  // 0x1aa
    pub weakness_string_id: u16,                  // 0x1ac
    pub unk1ae: [u16; 16],                        // 0x1ae
    pub wibble_h: u8,                             // 0x1ce
    pub lean_h: [u8; 3],                          // 0x1cf
    pub wibble_v: u8,                             // 0x1d2
    pub lean_v: [u8; 3],                          // 0x1d3
    pub terrain_id: u8,                           // 0x1d6
    pub starting_health: u16,                     // 0x1d7
    pub max_health_type_terrain_id: u8,           // 0x1d9
    pub destroyed_type_terrain_id: u8,            // 0x1da
    pub terrain_light: Color,                     // 0x1db
    pub texture_frames: u8,                       // 0x1de
    pub sound_category: String,                   // 0x1df
    pub max_health: u16,                          // 0x1ff
    pub ambient_light: Color,                     // 0x201
    pub sound_category_first_person: String,      // 0x204
    pub unk224: u32,                              // 0x224
}

impl Terrain {
    /// Есть ли у тайла флаг.
    pub fn has_flag(&self, flag: u32) -> bool {
        (self.flags & flag) == flag
    }
}

/// Порт `KwdFile.readTerrain(KwdHeader, IResourceReader)`.
pub fn read_terrain(header: &KwdHeader, r: &mut ByteReader) -> Result<Vec<Terrain>, KwdError> {
    let data = r.read_bytes(header.data_size as usize)?;
    let mut reader = ByteReader::new(data);

    let mut result = Vec::with_capacity(header.item_count as usize);
    for _ in 0..header.item_count {
        let offset = reader.position();
        let mut terrain = Terrain::default();

        terrain.name = java_trim(&reader.read_string(32)?).to_string();
        terrain.complete_resource = read_art_resource(&mut reader)?;
        terrain.side_resource = read_art_resource(&mut reader)?;
        terrain.top_resource = read_art_resource(&mut reader)?;
        terrain.tagged_top_resource = read_art_resource(&mut reader)?;
        terrain.slab_light = super::art::read_light(&mut reader)?;
        terrain.depth = reader.read_i32_as_float()?;
        terrain.light_height = reader.read_i32_as_float()?;
        terrain.flags = reader.read_u32()? & terrain_flag::MASK;
        terrain.damage = reader.read_u16()?;
        terrain.editor_texture_id = reader.read_u16()?;
        terrain.unk198 = reader.read_u16()?;
        terrain.gold_value = reader.read_u16()?;
        terrain.mana_gain = reader.read_u16()?;
        terrain.max_mana_gain = reader.read_u16()?;
        terrain.tooltip_string_id = reader.read_u16()?;
        terrain.name_string_id = reader.read_u16()?;
        terrain.max_health_effect_id = reader.read_u16()?;
        terrain.destroyed_effect_id = reader.read_u16()?;
        terrain.general_description_string_id = reader.read_u16()?;
        terrain.strength_string_id = reader.read_u16()?;
        terrain.weakness_string_id = reader.read_u16()?;
        for slot in &mut terrain.unk1ae {
            *slot = reader.read_u16()?;
        }
        terrain.wibble_h = reader.read_u8()?;
        for slot in &mut terrain.lean_h {
            *slot = reader.read_u8()?;
        }
        terrain.wibble_v = reader.read_u8()?;
        for slot in &mut terrain.lean_v {
            *slot = reader.read_u8()?;
        }
        terrain.terrain_id = reader.read_u8()?;
        terrain.starting_health = reader.read_u16()?;
        terrain.max_health_type_terrain_id = reader.read_u8()?;
        terrain.destroyed_type_terrain_id = reader.read_u8()?;
        terrain.terrain_light = read_color(&mut reader)?;
        terrain.texture_frames = reader.read_u8()?;
        terrain.sound_category = java_trim(&reader.read_string(32)?).to_string();
        terrain.max_health = reader.read_u16()?;
        terrain.ambient_light = read_color(&mut reader)?;
        terrain.sound_category_first_person = java_trim(&reader.read_string(32)?).to_string();
        terrain.unk224 = reader.read_u32()?;

        check_offset(header, &mut reader, offset)?;

        result.push(terrain);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kwd::MapDataType;

    fn header(data_len: usize) -> KwdHeader {
        KwdHeader {
            id: MapDataType::TERRAIN,
            size: 56 + data_len as u64,
            header_size: 56,
            check_one: 0,
            item_count: 1,
            width: 0,
            height: 0,
            unknown: 0,
            date_created: None,
            date_modified: None,
            check_two: 0,
            data_size: data_len as u32,
        }
    }

    #[test]
    fn terrain_flags_are_masked() {
        // flags @ 32 (name) + 4*84 (art) + 24 (light) + 4 + 4 = 400
        let mut data = vec![0u8; 600];
        data[400..404].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut r = ByteReader::new(&data);
        let terrains = read_terrain(&header(data.len()), &mut r).unwrap();
        assert_eq!(terrains[0].flags, terrain_flag::MASK);
        // 0x0040_0000 не объявлен (между COLOR_BLUE и DWARF_CAN_DIG_THROUGH).
        assert_eq!(terrains[0].flags & 0x0040_0000, 0);
        assert!(!terrains[0].has_flag(0x0040_0000));
    }
}

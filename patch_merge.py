import re

p = 'crates/ok-assets/src/kwd/mod.rs'
src = open(p, encoding='utf-8').read()

# THINGS: append
old = '''                MapDataType::THINGS => {
                    if self.things.is_some() {
                        warn!("Overrides things!");
                    }
                    self.things = Some(things::read_things(&header, r)?);
                }'''
new = '''                MapDataType::THINGS => {
                    // Порт readThings: вторая секция ДОБАВЛЯЕТ к существующим
                    let read = things::read_things(&header, r)?;
                    match &mut self.things {
                        Some(list) => list.extend(read),
                        None => self.things = Some(read),
                    }
                }'''
assert old in src, 'things'
src = src.replace(old, new)

def merge_block(name, field, key_expr, fname, loop_var):
    old = f'''                MapDataType::{name} => {{
                    if self.{field}.is_some() {{
                        warn!("Overrides {field}!");
                    }}
                    let list = {fname}(&header, r)?;
                    let mut map = BTreeMap::new();
                    for {loop_var} in list {{
                        map.insert({key_expr}, {loop_var});
                    }}
                    self.{field} = Some(map);
                }}'''
    new = f'''                MapDataType::{name} => {{
                    if self.{field}.is_some() {{
                        warn!("Overrides {field}!");
                    }}
                    let list = {fname}(&header, r)?;
                    let map = self.{field}.get_or_insert_with(BTreeMap::new);
                    for {loop_var} in list {{
                        map.insert({key_expr}, {loop_var});
                    }}
                }}'''
    assert old in src, name
    return src.replace(old, new)

# TERRAIN особый
old = '''                MapDataType::TERRAIN => {
                    if self.terrain_tiles.is_some() {
                        warn!("Overrides terrain!");
                    }
                    let terrains = terrain::read_terrain(&header, r)?;
                    // Порт setWater/setLava из readTerrain: первый WATER/LAVA
                    let mut map = BTreeMap::new();
                    for t in terrains {
                        map.insert(t.terrain_id, t);
                    }
                    self.terrain_tiles = Some(map);
                }'''
new = '''                MapDataType::TERRAIN => {
                    if self.terrain_tiles.is_some() {
                        warn!("Overrides terrain!");
                    }
                    let terrains = terrain::read_terrain(&header, r)?;
                    let map = self.terrain_tiles.get_or_insert_with(BTreeMap::new);
                    // Порт: вторая секция переопределяет отдельные id
                    for t in terrains {
                        map.insert(t.terrain_id, t);
                    }
                }'''
assert old in src, 'terrain'
src = src.replace(old, new)

src = merge_block('ROOMS', 'rooms', 'room.room_id', 'catalog::read_rooms', 'room')
src = merge_block('OBJECTS', 'objects', 'object.object_id', 'catalog::read_objects', 'object')
src = merge_block('PLAYERS', 'players', 'player.player_id', 'catalog::read_players', 'player')
src = merge_block('CREATURES', 'creatures', 'creature.creature_id', 'creatures::read_creatures', 'creature')
src = merge_block('SHOTS', 'shots', 'shot.shot_id', 'catalog2::read_shots', 'shot')
src = merge_block('DOORS', 'doors', 'door.door_id', 'catalog2::read_doors', 'door')
src = merge_block('TRAPS', 'traps', 'trap.trap_id', 'catalog2::read_traps', 'trap')
src = merge_block('CREATURE_SPELLS', 'creature_spells', 'spell.creature_spell_id', 'catalog2::read_creature_spells', 'spell')
src = merge_block('KEEPER_SPELLS', 'keeper_spells', 'spell.keeper_spell_id', 'catalog2::read_keeper_spells', 'spell')
src = merge_block('EFFECT_ELEMENTS', 'effect_elements', 'element.effect_element_id', 'catalog2::read_effect_elements', 'element')
src = merge_block('EFFECTS', 'effects', 'effect.effect_id', 'catalog2::read_effects', 'effect')

open(p, 'w', encoding='utf-8', newline='\n').write(src)
print('OK')

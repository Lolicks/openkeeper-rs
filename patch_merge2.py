import re

p = 'crates/ok-assets/src/kwd/mod.rs'
src = open(p, encoding='utf-8').read()

# Общий паттерн: MapDataType::X => { if self.F.is_some() { warn } ... let mut map = ...; for v in list { map.insert(KEY, v); } self.F = Some(map); }
# Заменяем на get_or_insert_with с последующим слиянием.
pattern = re.compile(
    r'MapDataType::(ROOMS|OBJECTS|PLAYERS|CREATURES|SHOTS|DOORS|TRAPS|CREATURE_SPELLS|KEEPER_SPELLS|EFFECT_ELEMENTS|EFFECTS) => \{\n'
    r'(\s+)if self\.(\w+)\.is_some\(\) \{\n'
    r'\s+warn!\("Overrides (\w+)!"\);\n'
    r'\s+\}\n'
    r'\s+let list = (\w+::\w+)\(&header, r\)\?\;\n'
    r'\s+let mut map = BTreeMap::new\(\);\n'
    r'\s+for (\w+) in list \{\n'
    r'\s+map\.insert\(([\w.]+), \6\);\n'
    r'\s+\}\n'
    r'\s+self\.\3 = Some\(map\);\n'
    r'\s+\}',
)

def repl(m):
    name, ind, field, warnname, fname, loopvar, key = m.group(1), m.group(2), m.group(3), m.group(4), m.group(5), m.group(6), m.group(7)
    return (
        f'MapDataType::{name} => {{\n'
        f'{ind}if self.{field}.is_some() {{\n'
        f'{ind}    warn!("Overrides {warnname}!");\n'
        f'{ind}}}\n'
        f'{ind}let list = {fname}(&header, r)?;\n'
        f'{ind}let map = self.{field}.get_or_insert_with(BTreeMap::new);\n'
        f'{ind}for {loop_var} in list {{\n'
        f'{ind}    map.insert({key}, {loop_var});\n'
        f'{ind}}}\n'
        f'{ind}}}'
    )

src, n = pattern.subn(repl, src)
print('заменено блоков:', n)

# THINGS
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
if old in src:
    src = src.replace(old, new)
    print('things: заменён')

# TERRAIN
old = '''                    let terrains = terrain::read_terrain(&header, r)?;
                    // Порт setWater/setLava из readTerrain: первый WATER/LAVA
                    let mut map = BTreeMap::new();
                    for t in terrains {
                        map.insert(t.terrain_id, t);
                    }
                    self.terrain_tiles = Some(map);'''
new = '''                    let terrains = terrain::read_terrain(&header, r)?;
                    let map = self.terrain_tiles.get_or_insert_with(BTreeMap::new);
                    // Порт: вторая секция переопределяет отдельные id
                    for t in terrains {
                        map.insert(t.terrain_id, t);
                    }'''
if old in src:
    src = src.replace(old, new)
    print('terrain: заменён')

open(p, 'w', encoding='utf-8', newline='\n').write(src)
print('OK')

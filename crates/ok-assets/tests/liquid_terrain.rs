//! Same synthetic level and catalogs as LiquidTerrainParityTest.java.
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::{BridgeTerrainType, KwdFile};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn block(name: &str, size: usize) -> Vec<u8> {
    let mut bytes = vec![0; size];
    for line in include_str!("fixtures/liquid_terrain.trace").lines() {
        let mut fields = line.split_ascii_whitespace();
        if fields.next() == Some(name) {
            let offset: usize = fields.next().unwrap().parse().unwrap();
            for (i, value) in fields.enumerate() {
                bytes[offset + i] = value.parse().unwrap();
            }
        }
    }
    bytes
}

fn loaded_level() -> KwdFile {
    static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "ok-liquids-{}-{nonce}-{sequence}",
        std::process::id()
    ));
    fs::create_dir(&root).unwrap();
    let level = root.join("level.kwd");
    fs::write(&level, block("level", 25811)).unwrap();
    fs::write(root.join("map.kld"), block("map", 40)).unwrap();
    fs::write(root.join("base.kwd"), block("base", 3983)).unwrap();
    let mut kwd = KwdFile::load(level).unwrap();
    kwd.load_level_set(&root).unwrap();
    fs::remove_dir_all(root).unwrap();

    let latest = &kwd.terrain_tiles.as_ref().unwrap()[&7];
    assert_eq!(latest.damage, 44);
    assert!(latest.has_flag(terrain_flag::SOLID));
    assert!(kwd.terrain_bridge(BridgeTerrainType::Water, 7).is_none());
    kwd
}

#[test]
fn water_is_kept_across_same_section_and_later_section_replacements() {
    let kwd = loaded_level();
    let water = kwd.terrain_bridge(BridgeTerrainType::Water, 8).unwrap();
    assert_eq!(water.terrain_id, 7);
    assert_eq!(water.damage, 11);
    assert!(water.has_flag(terrain_flag::WATER));
    assert!(std::ptr::eq(water, kwd.water_terrain().unwrap()));
}

#[test]
fn lava_binds_to_the_first_matching_record_not_the_first_record_with_its_id() {
    let kwd = loaded_level();
    let lava = kwd.terrain_bridge(BridgeTerrainType::Lava, 8).unwrap();
    assert_eq!(lava.terrain_id, 7);
    assert_eq!(lava.damage, 22);
    assert!(lava.has_flag(terrain_flag::LAVA));
    assert!(std::ptr::eq(lava, kwd.lava_terrain().unwrap()));
}

#[test]
fn id_only_catalogs_still_resolve_undisplaced_liquids() {
    let both = Terrain {
        terrain_id: 3,
        flags: terrain_flag::WATER | terrain_flag::LAVA,
        ..Terrain::default()
    };
    let kwd = KwdFile {
        water_terrain_id: Some(3),
        lava_terrain_id: Some(3),
        terrain_tiles: Some([(3, both)].into()),
        ..KwdFile::default()
    };
    let current = &kwd.terrain_tiles.as_ref().unwrap()[&3];
    assert!(std::ptr::eq(current, kwd.water_terrain().unwrap()));
    assert!(std::ptr::eq(current, kwd.lava_terrain().unwrap()));
}

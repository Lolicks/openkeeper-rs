//! Диагностика исследований на KWD-уровне без запуска ИИ и рендера.

use std::path::Path;
use std::process::ExitCode;

use ok_assets::kwd::KwdFile;
use ok_core::Config;
use ok_game::researchable::ResearchableEntity;
use ok_game::world::{library::LibraryItem, ResearchTick, World};

pub fn run(args: &[String], config: &Config) -> ExitCode {
    if let Err(message) = diagnose(args, config) {
        eprintln!("{message}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn diagnose(args: &[String], config: &Config) -> Result<(), String> {
    let usage = "Использование: openkeeper-rs research <уровень.kwd> [<x> <y> <очки>...]";
    let (level, steps) = match args {
        [level] => (level, None),
        [level, x, y, points @ ..] if !points.is_empty() => {
            let x: u16 = x
                .parse()
                .map_err(|_| format!("Неверная координата x: {x}"))?;
            let y: u16 = y
                .parse()
                .map_err(|_| format!("Неверная координата y: {y}"))?;
            let points = points
                .iter()
                .map(|points| {
                    points
                        .parse::<i32>()
                        .map_err(|_| format!("Неверное число очков: {points}"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            (level, Some(((x, y), points)))
        }
        _ => return Err(usage.to_owned()),
    };
    let (_, mut world) = load_world(level, config)?;

    let mut found = false;
    for (index, room) in world.rooms.iter().enumerate() {
        if let Some(storage) = world.library(index as u32) {
            found = true;
            let shelves: Vec<_> = storage.shelf_tiles().collect();
            println!(
                "library #{index} owner={} shelves={shelves:?} stored={}/{} researchers={} target={}",
                room.owner_id, storage.used_capacity(), storage.max_capacity(),
                storage.researcher_capacity(), target(&world, room.owner_id),
            );
        }
    }
    if !found {
        println!("На уровне нет библиотек.");
    }

    if let Some((tile, points)) = steps {
        let room_index = world
            .tile(tile.0, tile.1)
            .and_then(|tile| tile.room_id)
            .filter(|&index| world.library(index).is_some())
            .ok_or_else(|| format!("На тайле {tile:?} нет библиотеки"))?;
        let player = world.rooms[room_index as usize].owner_id;
        for (index, points) in points.into_iter().enumerate() {
            let result = world.tick_library_research(tile, player, points);
            let book = match result {
                ResearchTick::InvalidLibrary => {
                    return Err(format!("Библиотека на тайле {tile:?} недоступна"))
                }
                ResearchTick::Progress => {
                    println!("tick {} points={points} progress", index + 1);
                    None
                }
                ResearchTick::WaitingForShelf => {
                    println!("tick {} points={points} waiting-for-shelf", index + 1);
                    None
                }
                ResearchTick::NoTarget => {
                    println!("tick {} points={points} no-target", index + 1);
                    None
                }
                ResearchTick::Stored(id) => {
                    let object = world.object(id).expect("stored book");
                    let Some(LibraryItem::SpellBook { kind, id }) = object.library_item else {
                        unreachable!("research stores a book");
                    };
                    let [x, y, z] = object.position;
                    let storage = world.library(room_index).expect("library");
                    println!(
                        "tick {} points={points} book={kind}:{id} object={} owner={} pos=({x:.4},{y:.4},{z:.4}) stored={}/{}",
                        index + 1, object.object_id, object.owner_id,
                        storage.used_capacity(), storage.max_capacity(),
                    );
                    let before = state(
                        world
                            .keeper(player)
                            .and_then(|keeper| keeper.available_researchable(kind, id)),
                    );
                    Some((kind, id, before))
                }
            };
            world.tick_stored_books();
            if let Some((kind, id, before)) = book {
                let after = state(
                    world
                        .keeper(player)
                        .and_then(|keeper| keeper.available_researchable(kind, id)),
                );
                println!("  before: {before}\n  after:  {after}");
            }
            println!("  target: {}", target(&world, player));
        }
    }
    Ok(())
}

pub(super) fn load_world(level: &str, config: &Config) -> Result<(KwdFile, World), String> {
    let mut kwd = KwdFile::load(Path::new(level))
        .map_err(|error| format!("Не удалось прочитать {level}: {error}"))?;
    kwd.load_level_set(&config.dk2_path)
        .map_err(|error| format!("Не удалось загрузить каталоги уровня: {error}"))?;
    let players: Vec<_> = kwd
        .players
        .as_ref()
        .map(|players| players.keys().copied().collect())
        .unwrap_or_default();
    let world = World::new(&kwd, &players).ok_or("Не удалось построить мир")?;
    Ok((kwd, world))
}

fn target(world: &World, player: u8) -> String {
    let current = world
        .keeper(player)
        .and_then(|keeper| keeper.current_research());
    let mut description = state(current);
    if let Some(cost) = world.research_target_cost(player) {
        description.push_str(&format!(" cost={cost}"));
    }
    description
}

fn state(item: Option<&ResearchableEntity>) -> String {
    item.map_or_else(
        || "-".to_owned(),
        |item| {
            format!(
                "{}:{} progress={} discovered={} upgraded={}",
                item.researchable_type().unwrap(),
                item.id(),
                item.research(),
                item.is_discovered(),
                item.is_upgraded()
            )
        },
    )
}

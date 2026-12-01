//! Прогон назначений и исследований на уже размещённых существах KWD.

use std::process::ExitCode;
use std::time::Duration;

use ok_assets::kwd::creatures::job_type;
use ok_core::Config;
use ok_game::keeper::KEEPER1_ID;
use ok_game::level_simulation::LevelSimulation;
use ok_game::world::{library::LibraryItem, CreatureCondition, WorldCreature};

use crate::research::load_world;

pub fn run(args: &[String], config: &Config) -> ExitCode {
    if let Err(error) = replay(args, config) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn replay(args: &[String], config: &Config) -> Result<(), String> {
    let [level, owner, seconds, seed] = args else {
        return Err(
            "Использование: openkeeper-rs research-replay <уровень.kwd> <игрок> <секунды> <seed>"
                .into(),
        );
    };
    let owner: u8 = owner.parse().map_err(|_| "Неверный ID игрока")?;
    let seconds: u32 = seconds
        .parse()
        .ok()
        .filter(|&seconds| (1..=3600).contains(&seconds))
        .ok_or("Длительность должна быть целым числом от 1 до 3600 секунд")?;
    let seed = seed.parse::<i64>().map_err(|_| "Неверный seed")?;
    let (kwd, mut world) = load_world(level, config)?;
    if world.keeper(owner).is_none() || i16::from(owner) < KEEPER1_ID {
        return Err(format!("На уровне нет хранителя {owner}"));
    }
    let definitions = kwd.creatures.as_ref().ok_or("Нет каталога существ")?;
    let researchers: Vec<_> = world
        .creatures()
        .filter(|(_, c)| {
            c.owner_id == owner
                && c.condition == CreatureCondition::Mobile
                && !c.worker
                && definitions.get(&c.creature_id).is_some_and(|def| {
                    def.happy_jobs
                        .iter()
                        .any(|job| job.job_type == job_type::RESEARCH)
                })
        })
        .map(|(id, _)| id)
        .collect();
    if researchers.is_empty() {
        return Err(format!("Нет размещённых исследователей игрока {owner}"));
    }
    let libraries: Vec<_> = world
        .rooms
        .iter()
        .enumerate()
        .filter_map(|(id, room)| {
            (room.owner_id == owner && !room.destroyed && world.library(id as u32).is_some())
                .then_some(id as u32)
        })
        .collect();
    let capacity: usize = libraries
        .iter()
        .filter_map(|&id| world.library(id))
        .map(|library| library.max_capacity())
        .sum();
    println!(
        "replay owner={owner} hz={} capacity={capacity}",
        world.logic_ticks_per_second()
    );
    for (i, &id) in researchers.iter().enumerate() {
        let c = world.creature(id).expect("placed creature");
        let [x, z] = c.pose.position;
        println!(
            "replay start {} id={} level={} rate={} pos={x:.4},{z:.4}",
            i + 1,
            c.creature_id,
            c.level,
            c.research_per_tick
        );
    }
    let mut simulation = LevelSimulation::research_only(&world, seed);
    simulation.advance_to(
        &mut world,
        &kwd,
        Duration::from_secs(u64::from(seconds)),
        |tick, world| {
            let keeper = world.keeper(owner).expect("selected keeper");
            let target = keeper.current_research().map_or_else(
                || "-".into(),
                |r| {
                    format!(
                        "{}:{}@{}",
                        r.researchable_type().unwrap(),
                        r.id(),
                        r.research()
                    )
                },
            );
            let jobs: Vec<_> = researchers
                .iter()
                .filter_map(|&id| world.creature(id))
                .map(researcher_state)
                .collect();
            let mut books: Vec<_> = libraries
                .iter()
                .filter_map(|&id| world.library(id))
                .flat_map(|library| library.stored_objects())
                .filter_map(|id| world.object(id))
                .filter_map(|obj| {
                    let LibraryItem::SpellBook { kind, id } = obj.library_item? else {
                        return None;
                    };
                    let [x, y, z] = obj.position;
                    let state = keeper.available_researchable(kind, id).map_or_else(
                        || "?".into(),
                        |r| format!("{}/{}", r.is_discovered(), r.is_upgraded()),
                    );
                    Some(format!("{kind}:{id}:{state}@{x:.4},{y:.4},{z:.4}"))
                })
                .collect();
            books.sort_unstable();
            println!(
                "replay tick={tick} jobs=[{}] target={target} books=[{}]",
                jobs.join(";"),
                books.join(";")
            );
        },
    );
    Ok(())
}

fn researcher_state(c: &WorldCreature) -> String {
    let [x, z] = c.pose.position;
    let Some(task) = c.research_work() else {
        return format!("{x:.4},{z:.4}:-");
    };
    let tile = task.furniture_tile;
    let phase = if task.elapsed.is_some() {
        "work"
    } else if c.navigation().is_some() {
        "walk"
    } else {
        return format!("{x:.4},{z:.4}:{},{}", tile.0, tile.1);
    };
    let [tx, tz] = task.position;
    let (fx, fz) = task.face;
    format!(
        "{x:.4},{z:.4}:{},{}@{tx:.4},{tz:.4}>{fx},{fz}:{phase}",
        tile.0, tile.1
    )
}

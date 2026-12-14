//! Диагностика маршрутов на установленных уровнях, без запуска игры.

use std::path::Path;
use std::process::ExitCode;

use ok_assets::kwd::KwdFile;
use ok_core::Config;
use ok_game::navigation::{Navigable, PathFinder};
use ok_game::World;

pub fn run(args: &[String], config: &Config) -> ExitCode {
    match diagnose(args, config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn diagnose(args: &[String], config: &Config) -> Result<(), String> {
    let usage =
        "Использование: openkeeper-rs navigation <уровень.kwd> <игрок> <x1> <y1> <x2> <y2> [...]";
    let [level, player, coordinates @ ..] = args else {
        return Err(usage.into());
    };
    if coordinates.is_empty() || coordinates.len() % 4 != 0 {
        return Err(usage.into());
    }
    let owner_id = player
        .parse::<u8>()
        .map_err(|_| format!("Неверный игрок: {player}"))?;
    let coordinates = coordinates
        .iter()
        .map(|value| {
            value
                .parse::<u16>()
                .map_err(|_| format!("Неверная координата: {value}"))
        })
        .collect::<Result<Vec<_>, _>>()?;

    let mut kwd = KwdFile::load(Path::new(level)).map_err(|e| format!("{level}: {e}"))?;
    kwd.load_level_set(&config.dk2_path)
        .map_err(|e| format!("Каталоги уровня: {e}"))?;
    let players: Vec<_> = kwd
        .players
        .iter()
        .flat_map(|players| players.keys().copied())
        .collect();
    let mut world = World::new(&kwd, &players).ok_or("Не удалось построить мир")?;
    let mover = Navigable {
        owner_id,
        ..Navigable::default()
    };
    for p in coordinates.as_chunks::<4>().0 {
        let (start, end) = ((p[0], p[1]), (p[2], p[3]));
        if world.tile(start.0, start.1).is_none() || world.tile(end.0, end.1).is_none() {
            return Err(format!("Координата вне карты: {start:?} -> {end:?}"));
        }
        world.begin_navigation_tick();
        let finder = PathFinder::new(&world, &kwd, mover);
        let path = finder.find_path(start, end).map_or_else(
            || "-".to_owned(),
            |path| {
                path.points
                    .into_iter()
                    .map(|(x, y)| format!("{x},{y}"))
                    .collect::<Vec<_>>()
                    .join(";")
            },
        );
        println!(
            "nav {},{} -> {},{} reach={} path={path}",
            start.0,
            start.1,
            end.0,
            end.1,
            finder.is_reachable(start, end)
        );
    }
    Ok(())
}

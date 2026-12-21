//! OpenKeeper-rs: точка входа (Windows-first).
//!
//! На Windows запускает меню; подкоманды диагностики остаются доступны через CLI.

use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ok_assets::kwd::KwdFile as KwdLevel;
use ok_assets::sound::{BankMapFile, SdtFile, SfChunk, SfData, SfFile};
use ok_assets::wad::WadFile;
use ok_core::Config;

mod navigation;
mod research;
mod research_replay;
#[cfg(any(windows, test))]
mod setup;

/// Java PathUtils stores the setup path via SettingUtils in the Java
/// working directory, not in the separate ~/.OpenKeeper user profile.
fn saved_java_dk2_path(directory: &Path) -> Option<PathBuf> {
    let settings = ok_render::campaign::CampaignProgress::load(directory.join("openkeeper.properties")).ok()?;
    let path = settings.get("DungeonKeeperIIFolder")?.trim();
    (!path.is_empty()).then(|| directory.join(path))
}

#[cfg(any(windows, test))]
fn starts_menu(verb: Option<&str>) -> bool {
    matches!(verb, None | Some("menu"))
}

#[test]
fn launch_defaults_to_menu_but_explicit_report_does_not() {
    assert!(starts_menu(None));
    assert!(starts_menu(Some("menu")));
    assert!(!starts_menu(Some("report")));
}

#[derive(Debug, Default, PartialEq, Eq)]
struct LaunchArgs {
    dk2: Option<PathBuf>,
    rest: Vec<String>,
    skip_intro: bool,
}

fn parse_launch_args(args: &[String]) -> Result<LaunchArgs, &'static str> {
    let mut parsed = LaunchArgs::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--dk2" {
            parsed.dk2 = Some(PathBuf::from(args.next().ok_or("--dk2 требует путь")?));
        } else if arg.eq_ignore_ascii_case("-nomovies") {
            // Java lowercases flags. This one only skips startup logos,
            // not campaign cutscenes or explicitly selected movies.
            parsed.skip_intro = true;
        } else {
            parsed.rest.push(arg.clone());
        }
    }
    Ok(parsed)
}

#[cfg(test)]
mod launch_args_tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<LaunchArgs, &'static str> {
        parse_launch_args(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn nomovies_preserves_the_default_windows_menu_route() {
        let default = parse(&[]).unwrap();
        assert_eq!(default, LaunchArgs::default());
        assert!(starts_menu(default.rest.first().map(String::as_str)));

        for flag in ["-nomovies", "-NoMovies"] {
            let parsed = parse(&[flag]).unwrap();
            assert!(parsed.skip_intro);
            assert!(starts_menu(parsed.rest.first().map(String::as_str)));
            assert_eq!(parsed.dk2, None);
        }
    }

    #[test]
    fn nomovies_is_a_launch_option_not_a_subcommand_or_the_dk2_path() {
        for args in [
            ["-nomovies", "menu", "--dk2", "C:/Dungeon Keeper 2"],
            ["--dk2", "C:/Dungeon Keeper 2", "menu", "-nomovies"],
        ] {
            let parsed = parse(&args).unwrap();
            assert_eq!(parsed, LaunchArgs {
                dk2: Some("C:/Dungeon Keeper 2".into()),
                rest: vec!["menu".into()],
                skip_intro: true,
            });
        }
        let path_literal = parse(&["--dk2", "-nomovies"]).unwrap();
        assert!(!path_literal.skip_intro);
        assert_eq!(path_literal.dk2, Some("-nomovies".into()));

        let diagnostic = parse(&["-nomovies", "report"]).unwrap();
        assert!(!starts_menu(diagnostic.rest.first().map(String::as_str)));
        assert_eq!(parse(&["-nomovies", "--dk2"]), Err("--dk2 требует путь"));
    }
}

fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = env::args().skip(1).collect();
    let LaunchArgs { dk2, rest, skip_intro } = match parse_launch_args(&args) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("{error}");
            return usage();
        }
    };
    #[cfg(not(windows))]
    let _ = skip_intro; // no startup movies in the CLI-only build

    let verb = rest.first().map(String::as_str);
    #[cfg(windows)]
    if starts_menu(verb) {
        return match setup::menu_install(dk2.as_deref()) {
            Ok(Some(config)) => match ok_render::menu::run(config.dk2_path, skip_intro) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    ok_render::show_error(&error);
                    ExitCode::FAILURE
                }
            },
            Ok(None) => ExitCode::SUCCESS, // user closed the folder picker
            Err(error) => {
                ok_render::show_error(&error);
                ExitCode::FAILURE
            }
        };
    }

    let config = match dk2 {
        Some(p) => match Config::from_path(&p) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("Ошибка: {e}");
                return ExitCode::FAILURE;
            }
        },
        None => match Config::detect_with_saved_path(|| {
            env::current_dir().ok().and_then(|dir| saved_java_dk2_path(&dir))
        }) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("Ошибка: {e}");
                return ExitCode::FAILURE;
            }
        },
    };
    println!("DK2 install: {}", config.dk2_path.display());

    match verb {
        #[cfg(not(windows))]
        None => default_report(&config),
        Some("report") => default_report(&config),
        #[cfg(windows)]
        Some("render") => {
            // render <map> [--shot <png> <задержка>] [--look <x> <z>]
            let pos = rest.iter().position(|a| a == "--shot");
            let shot = match pos {
                Some(i) => match (rest.get(i + 1), rest.get(i + 2)) {
                    (Some(p), Some(d)) => match d.parse::<f32>() {
                        Ok(d) => Some((p.clone(), d)),
                        Err(_) => {
                            eprintln!("--shot: задержка должна быть числом");
                            return ExitCode::FAILURE;
                        }
                    },
                    _ => {
                        eprintln!("--shot требует <png> <задержка-сек>");
                        return ExitCode::FAILURE;
                    }
                },
                None => None,
            };
            // Отладка камеры: смотреть в произвольный тайл карты.
            let look = match rest.iter().position(|a| a == "--look") {
                Some(i) => match (rest.get(i + 1), rest.get(i + 2)) {
                    (Some(x), Some(z)) => match (x.parse::<f32>(), z.parse::<f32>()) {
                        (Ok(x), Ok(z)) => Some([x, z]),
                        _ => {
                            eprintln!("--look: нужны числа <x> <z>");
                            return ExitCode::FAILURE;
                        }
                    },
                    _ => {
                        eprintln!("--look требует <x> <z>");
                        return ExitCode::FAILURE;
                    }
                },
                None => None,
            };
            // Отладка камеры: абсолютная высота (приближение).
            let zoom = match rest.iter().position(|a| a == "--zoom") {
                Some(i) => match rest.get(i + 1).and_then(|v| v.parse::<f32>().ok()) {
                    Some(z) => Some(z),
                    None => {
                        eprintln!("--zoom: нужна высота камеры");
                        return ExitCode::FAILURE;
                    }
                },
                None => None,
            };
            match rest.get(1) {
                Some(k) => cmd_render(Path::new(k), &config, shot, look, zoom),
                None => {
                    eprintln!("Использование: openkeeper-rs render <уровень.kwd> [--shot <png> <задержка>] [--look <x> <z>] [--zoom <высота>]");
                    ExitCode::FAILURE
                }
            }
        }
        Some("list") => match rest.get(1) {
            Some(w) => cmd_list(Path::new(w)),
            None => {
                eprintln!("Использование: openkeeper-rs list <wad>");
                ExitCode::FAILURE
            }
        },
        Some("verify") => match rest.get(1) {
            Some(w) => cmd_verify(Path::new(w)),
            None => {
                eprintln!("Использование: openkeeper-rs verify <wad>");
                ExitCode::FAILURE
            }
        },
        Some("campaign-check") => match rest.get(1) {
            Some(path) => match check_campaign_mission(Path::new(path), &config) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{path}: {error}");
                    ExitCode::FAILURE
                }
            },
            None => {
                eprintln!("openkeeper-rs campaign-check <mission.kwd>");
                ExitCode::FAILURE
            }
        },
        Some("map") => match rest.get(1) {
            Some(k) => cmd_map(Path::new(k), &config),
            None => {
                eprintln!("Использование: openkeeper-rs map <уровень.kwd>");
                ExitCode::FAILURE
            }
        },
        Some("research") => research::run(&rest[1..], &config),
        Some("research-replay") => research_replay::run(&rest[1..], &config),
        Some("navigation") => navigation::run(&rest[1..], &config),
        Some("kmf") => match rest.get(1) {
            Some(w) => cmd_kmf(Path::new(w)),
            None => {
                eprintln!("Использование: openkeeper-rs kmf <Meshes.WAD>");
                ExitCode::FAILURE
            }
        },
        Some("kcs") => match rest.get(1) {
            Some(f) => cmd_kcs(Path::new(f)),
            None => {
                eprintln!("Использование: openkeeper-rs kcs <файл.kcs>");
                ExitCode::FAILURE
            }
        },
        Some("hiscores") => match rest.get(1) {
            Some(f) => cmd_hiscores(Path::new(f)),
            None => {
                eprintln!("Использование: openkeeper-rs hiscores <HiScores.dat>");
                ExitCode::FAILURE
            }
        },
        Some("str") => match rest.get(1) {
            Some(f) => cmd_str(Path::new(f)),
            None => {
                eprintln!("Использование: openkeeper-rs str <файл.str>");
                ExitCode::FAILURE
            }
        },
        Some("sdt") => match rest.get(1) {
            Some(f) => cmd_sdt(Path::new(f)),
            None => {
                eprintln!("Использование: openkeeper-rs sdt <файл.sdt>");
                ExitCode::FAILURE
            }
        },
        Some("bankmap") => match rest.get(1) {
            Some(f) => cmd_bankmap(Path::new(f)),
            None => {
                eprintln!("Использование: openkeeper-rs bankmap <*BANK.map>");
                ExitCode::FAILURE
            }
        },
        Some("sfxmap") => match rest.get(1) {
            Some(f) => cmd_sfxmap(Path::new(f)),
            None => {
                eprintln!("Использование: openkeeper-rs sfxmap <*SFX.map>");
                ExitCode::FAILURE
            }
        },
        Some("loadingscreen") => match rest.get(1) {
            Some(f) => cmd_loadingscreen(Path::new(f)),
            None => {
                eprintln!("Использование: openkeeper-rs loadingscreen <файл.444>");
                ExitCode::FAILURE
            }
        },
        Some("sf") => match rest.get(1) {
            Some(f) => cmd_sf(Path::new(f)),
            None => {
                eprintln!("Использование: openkeeper-rs sf <файл.sf2>");
                ExitCode::FAILURE
            }
        },
        Some("bf4") => match (rest.get(1), rest.get(2)) {
            (Some(f), Some(out_dir)) => cmd_bf4(Path::new(f), Path::new(out_dir)),
            _ => {
                eprintln!("Использование: openkeeper-rs bf4 <файл.bf4> <папка-вывода>");
                ExitCode::FAILURE
            }
        },
        Some("spr") => match (rest.get(1), rest.get(2)) {
            (Some(f), Some(out_dir)) => cmd_spr(Path::new(f), Path::new(out_dir)),
            _ => {
                eprintln!("Использование: openkeeper-rs spr <файл.spr> <папка-вывода>");
                ExitCode::FAILURE
            }
        },
        Some("textures") => match (rest.get(1), rest.get(2)) {
            (Some(dat), Some(out_dir)) => cmd_textures(
                Path::new(dat),
                Path::new(out_dir),
                rest.get(3).map(String::as_str),
                rest.get(4).is_some_and(|arg| arg == "hash"),
            ),
            _ => {
                eprintln!("Использование: openkeeper-rs textures <EngineTextures.dat> <папка-вывода> [фильтр-имени] [hash]");
                ExitCode::FAILURE
            }
        },
        Some("extract") => match (rest.get(1), rest.get(2), rest.get(3)) {
            (Some(w), Some(name), Some(out)) => cmd_extract(Path::new(w), name, Path::new(out)),
            _ => {
                eprintln!("Использование: openkeeper-rs extract <wad> <имя> <файл-назначения>");
                ExitCode::FAILURE
            }
        },
        Some("extract-all") => match (rest.get(1), rest.get(2)) {
            (Some(w), Some(dir)) => cmd_extract_all(Path::new(w), Path::new(dir)),
            _ => {
                eprintln!("Использование: openkeeper-rs extract-all <wad> <папка>");
                ExitCode::FAILURE
            }
        },
        #[cfg(not(windows))]
        Some("menu" | "render") => {
            eprintln!("Оконный режим Direct3D 9 доступен только в Windows.");
            ExitCode::FAILURE
        },
        #[cfg(windows)]
        None => unreachable!("Windows menu was dispatched before CLI parsing"),
        Some(other) => {
            eprintln!("Неизвестная команда: {other}");
            usage()
        }
    }
}

fn usage() -> ExitCode {
    eprintln!(
        "Использование:\n  openkeeper-rs [--dk2 <путь>] [-nomovies] [команда]\n  -nomovies          пропустить только вступительные ролики\n\nКоманды:\n  (без команды)      главное меню на Windows\n  report             отчёт по EngineTextures.WAD из установки DK2\n  list <wad>         список содержимого архива\n  extract <wad> <имя> <файл>\n  extract-all <wad> <папка>\n  sdt <файл.sdt>     список записей SDT-архива\n  bankmap <*.map>    список архивов *BANK.map\n  sfxmap <*.map>     дерево *SFX.map\n  loadingscreen <файл.444>\n  sf <файл.sf2>      дерево чанков SoundFont 2\n  research <уровень.kwd> [<x> <y> <очки>...]\n  research-replay <уровень.kwd> <игрок> <секунды> <seed>\n  navigation <уровень.kwd> <игрок> <x1> <y1> <x2> <y2> [...]\n  menu               главное меню (D3D9, оригинальные ассеты DK2)"
    );
    ExitCode::FAILURE
}

/// Явная команда report: полный прогон EngineTextures.WAD через парсер
/// и распаковку — проверка порта на реальных данных игры.
fn default_report(config: &Config) -> ExitCode {
    let wad_path = config.data_path().join("EngineTextures.WAD");
    let wad = match WadFile::open(&wad_path) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("Не удалось открыть {}: {e}", wad_path.display());
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{}: {} записей",
        wad_path.display(),
        wad.wad_file_entry_count()
    );

    let entries: Vec<&str> = wad.wad_file_entries().take(10).collect();
    for name in &entries {
        let entry = wad.entry(name).unwrap();
        println!(
            "  {name} (тип: {:?}, {} -> {} байт)",
            entry.entry_type, entry.compressed_size, entry.size
        );
    }
    if wad.wad_file_entry_count() > entries.len() {
        println!("  … и ещё {} записей", wad.wad_file_entry_count() - entries.len());
    }

    // Полная проверка распаковки всех сжатых записей
    let mut compressed = 0usize;
    let mut decompressed_ok = 0usize;
    let mut size_mismatch = 0usize;
    let mut total_bytes = 0u64;
    for name in wad.wad_file_entries() {
        let entry = wad.entry(name).unwrap();
        if !entry.is_compressed() {
            continue;
        }
        compressed += 1;
        match wad.get_file_data(name) {
            Ok(data) => {
                if data.len() as u32 == entry.size {
                    decompressed_ok += 1;
                } else {
                    size_mismatch += 1;
                    eprintln!(
                        "  РАСХОЖДЕНИЕ: {name}: ожидалось {} байт, получено {}",
                        entry.size,
                        data.len()
                    );
                }
                total_bytes += data.len() as u64;
            }
            Err(e) => eprintln!("  ОШИБКА распаковки {name}: {e}"),
        }
    }
    println!(
        "Распаковка: {compressed} сжатых записей, {decompressed_ok} ок, {size_mismatch} расхождений размера, {total_bytes} байт распаковано"
    );

    if size_mismatch == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn cmd_verify(wad_path: &Path) -> ExitCode {
    let wad = match WadFile::open(wad_path) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("Не удалось открыть {}: {e}", wad_path.display());
            return ExitCode::FAILURE;
        }
    };
    println!("{}: {} записей", wad_path.display(), wad.wad_file_entry_count());
    let mut compressed = 0usize;
    let mut decompressed_ok = 0usize;
    let mut size_mismatch = 0usize;
    let mut errors = 0usize;
    let mut total_bytes = 0u64;
    for name in wad.wad_file_entries() {
        let entry = wad.entry(name).unwrap();
        if !entry.is_compressed() {
            continue;
        }
        compressed += 1;
        match wad.get_file_data(name) {
            Ok(data) => {
                if data.len() as u32 == entry.size {
                    decompressed_ok += 1;
                } else {
                    size_mismatch += 1;
                    eprintln!(
                        "  РАСХОЖДЕНИЕ: {name}: ожидалось {} байт, получено {}",
                        entry.size,
                        data.len()
                    );
                }
                total_bytes += data.len() as u64;
            }
            Err(e) => {
                errors += 1;
                eprintln!("  ОШИБКА распаковки {name}: {e}");
            }
        }
    }
    println!(
        "Распаковка: {compressed} сжатых записей, {decompressed_ok} ок, {size_mismatch} расхождений размера, {errors} ошибок, {total_bytes} байт распаковано"
    );
    if size_mismatch == 0 && errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Порт проверки KWD-уровня: LEVEL + карта + все каталоги по путям.
fn check_campaign_mission(path: &Path, config: &Config) -> Result<(), String> {
    use ok_game::level_simulation::LevelSimulation;
    use ok_game::triggers_logic::TriggerControl;
    const LOCAL: u8 = 3;
    let mut kwd = KwdLevel::load(path).map_err(|e| e.to_string())?;
    kwd.load_level_set(&config.dk2_path).map_err(|e| e.to_string())?;
    let players = kwd.players.as_ref().ok_or("missing player catalog")?;
    let root = players.get(&LOCAL).ok_or("missing local keeper")?.trigger_id;
    let triggers = kwd.triggers.as_deref().ok_or("missing mission triggers")?;
    let control = TriggerControl::load(triggers, root, Some(LOCAL)).ok_or("missing local trigger root")?;
    if !control.has_win_action() {
        return Err(format!("no WIN_GAME under player {LOCAL} root {root}"));
    }
    let ids: Vec<_> = players.keys().copied().collect();
    let mut world = ok_game::World::new(&kwd, &ids).ok_or("cannot create world")?;
    world.enable_fog_of_war(&kwd, LOCAL);
    let mut simulation = LevelSimulation::local_session(&world, 42, LOCAL);
    let mut ticks = 0;
    simulation.advance_to(&mut world, &kwd, std::time::Duration::from_secs(1), |_, _| ticks += 1);
    let result = world.game_result(LOCAL);
    if ticks == 0 || !matches!(result, ok_game::world::GameResult::None) {
        return Err(format!("unexpected startup state {result:?} after {ticks} ticks"));
    }
    println!("campaign-ok root={root} triggers={} ticks={ticks} rooms={} creatures={}",
        triggers.len(), world.rooms.len(), world.creatures().count());
    Ok(())
}

fn cmd_map(kwd_path: &Path, config: &Config) -> ExitCode {
    let mut kwd = match KwdLevel::load(kwd_path) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("Не удалось прочитать {}: {e}", kwd_path.display());
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = kwd.load_level_set(&config.dk2_path) {
        eprintln!("Не удалось загрузить каталоги уровня: {e}");
        return ExitCode::FAILURE;
    }
    let Some(level) = &kwd.level else {
        eprintln!("В файле нет секции LEVEL");
        return ExitCode::FAILURE;
    };
    let _ = level; // используется ниже

    println!("Уровень: \"{}\"", level.name);
    if !level.description.is_empty() {
        let mut desc = level.description.clone();
        if desc.len() > 120 {
            desc.truncate(120);
            desc.push('…');
        }
        println!("Описание: {desc}");
    }
    println!(
        "Автор: {}; тиков/сек: {}; триггер #{}; флаги: 0x{:04X}",
        level.author, level.ticks_per_sec, level.trigger_id, level.lvl_flags
    );
    if let Some(pc) = level.player_count {
        println!("Игроков: {pc}; саундтрек: {}; сообщение: {}", level.soundtrack, level.sound_category);
    }
    if !level.messages.is_empty() {
        println!("Сообщений: {}", level.messages.len());
    }
    println!("Пути ({}):", level.paths.len());
    for path in &level.paths {
        println!("  {: <16} {}", path.id.name(), path.path);
    }

    // Итоги агрегированной загрузки (как в оригинале: MAP + все каталоги)
    match &kwd.map {
        Some(map) => {
            println!(
                "Карта: {} × {} тайлов ({} байт данных)",
                map.width,
                map.height,
                (map.width * map.height * 4) as u64
            );
            // Гистограмма terrain id с именами из каталога
            let mut hist = std::collections::BTreeMap::new();
            for tile in &map.tiles {
                *hist.entry(tile.terrain_id).or_insert(0u64) += 1;
            }
            let mut counts: Vec<(u8, u64)> = hist.into_iter().collect();
            counts.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
            println!("Terrain (top 10):");
            for (id, count) in counts.iter().take(10) {
                match kwd.terrain_tiles.as_ref().and_then(|c| c.get(id)) {
                    Some(t) => {
                        let res = |r: &Option<ok_assets::kwd::art::ArtResource>| {
                            r.as_ref()
                                .map(|r| r.name.clone())
                                .unwrap_or_else(|| "-".to_string())
                        };
                        println!(
                            "  terrain {id: >3} \"{}\": {count} тайлов (complete={} top={} side={})",
                            t.name,
                            res(&t.complete_resource),
                            res(&t.top_resource),
                            res(&t.side_resource)
                        );
                    }
                    None => println!("  terrain {id: >3}: {count} тайлов"),
                }
            }
        }
        None => {
            eprintln!("Секция MAP не загрузилась");
            return ExitCode::FAILURE;
        }
    }

    if let Some(terrains) = &kwd.terrain_tiles {
        let torch: Vec<_> = terrains
            .values()
            .filter(|t| t.has_flag(ok_assets::kwd::terrain::terrain_flag::TORCH))
            .collect();
        println!("Terrain с TORCH ({}):", torch.len());
        for t in torch {
            println!(
                "  terrain {: >3} \"{}\" solid={} impenetrable={} h={:.2} side={} top={}",
                t.terrain_id,
                t.name,
                t.has_flag(ok_assets::kwd::terrain::terrain_flag::SOLID),
                t.has_flag(ok_assets::kwd::terrain::terrain_flag::IMPENETRABLE),
                t.light_height,
                t.side_resource.as_ref().map(|r| r.name.as_str()).unwrap_or("-"),
                t.top_resource.as_ref().map(|r| r.name.as_str()).unwrap_or("-")
            );
        }
    }

    if let Some(rooms) = &kwd.rooms {
        println!("Комнаты ({}):", rooms.len());
        for room in rooms.values().take(40) {
            let complete = room
                .complete_resource
                .as_ref()
                .map(|r| r.name.as_str())
                .unwrap_or("-");
            let wall = room
                .wall_resource
                .as_ref()
                .map(|r| r.name.as_str())
                .unwrap_or("-");
            println!(
                "  id {: >2} \"{}\" cost={} terrain={} construction={:?} flags=0x{:X} objects={:?} torch={} torch_color=({},{},{}) torch_h={:.2} torch_i={} torch_r={:.2} complete={} wall={}",
                room.room_id,
                room.name,
                room.cost,
                room.terrain_id,
                room.tile_construction,
                room.flags,
                room.objects,
                room.torch.as_ref().map(|r| r.name.as_str()).unwrap_or("-"),
                room.torch_color.red,
                room.torch_color.green,
                room.torch_color.blue,
                room.torch_height,
                room.torch_intensity,
                room.torch_radius,
                complete,
                wall
            );
        }
        if rooms.len() > 8 {
            println!("  … и ещё {}", rooms.len() - 8);
        }
    }

    // Порт `new MapData + loadRooms`: проверка, что комнаты ищутся по
    // terrain id (`getRoomByTerrain`), а не по room id.
    let player_ids: Vec<u8> = kwd
        .players
        .as_ref()
        .map(|p| p.keys().copied().collect())
        .unwrap_or_default();
    match ok_game::World::new(&kwd, &player_ids) {
        Some(world) => {
            println!("Мир: {} комнат(ы)", world.rooms.len());
            let heart_delay_variable =
                ok_assets::kwd::variables::MiscType::TimeBeforeDungeonHeartConstructionBegins
                    .value();
            println!(
                "  задержка строительства сердца (var {}) = {}",
                heart_delay_variable,
                world.level_variable(heart_delay_variable)
            );
            for room in world.rooms.iter().take(16) {
                let room_def = kwd
                    .rooms_by_terrain_id
                    .as_ref()
                    .and_then(|r| r.get(&room.terrain_id));
                let name = room_def.map(|r| r.name.as_str()).unwrap_or("?");
                let terrain = kwd.terrain_tiles.as_ref().and_then(|t| t.get(&room.terrain_id));
                let res = |r: &Option<ok_assets::kwd::art::ArtResource>| {
                    r.as_ref().map(|r| r.name.clone()).unwrap_or_else(|| "-".to_string())
                };
                // Порт `EntityInstance.getCenter()` — центр bounds, не среднее.
                let center = room.center().unwrap_or((0, 0));
                let floor_pieces = room_def
                    .map(|r| ok_render::room_floor::build_floor(room, r).len())
                    .unwrap_or(0);
                let wall_tiles: usize = room
                    .wall_sections
                    .iter()
                    .map(|section| section.coordinates.len())
                    .sum();
                println!(
                    "  room_id={: >2} terrain={: >3} \"{}\" owner={} тайлов={} центр=({},{}) пол={} кусков стены={} секций/{} тайлов thing={} hp0={} destroyed={} terrain_res=({}/{}/{})",
                    room.room_id,
                    room.terrain_id,
                    name,
                    room.owner_id,
                    room.coordinates.len(),
                    center.0,
                    center.1,
                    floor_pieces,
                    room.wall_sections.len(),
                    wall_tiles,
                    room.has_thing,
                    room.initial_health,
                    room.destroyed,
                    res(&terrain.and_then(|t| t.complete_resource.clone())),
                    res(&terrain.and_then(|t| t.top_resource.clone())),
                    res(&terrain.and_then(|t| t.side_resource.clone())),
                );
                if !room.wall_sections.is_empty() {
                    for section in &room.wall_sections {
                        println!(
                            "    стена {:?}: {} тайлов, {:?}..{:?}",
                            section.direction,
                            section.coordinates.len(),
                            section.coordinates.first(),
                            section.coordinates.last()
                        );
                    }
                }
            }
            if world.rooms.len() > 16 {
                println!("  … и ещё {}", world.rooms.len() - 16);
            }

            // Диагностика объектов карты (`Thing.Object`, сердце, мебель, двери).
            let object_count = world.objects().count();
            println!("Объекты мира: {object_count}");
            let mut object_histogram: std::collections::BTreeMap<u8, usize> =
                Default::default();
            for (_, object) in world.objects() {
                *object_histogram.entry(object.object_id).or_default() += 1;
            }
            println!("  по id: {:?}", object_histogram);
            for (_, object) in world.objects().take(40) {
                println!(
                    "  id={: >3} owner={} pos=({:.3}, {:.3}, {:.3}) rot={:.3}",
                    object.object_id,
                    object.owner_id,
                    object.position[0],
                    object.position[1],
                    object.position[2],
                    object.rotation
                );
            }
            if object_count > 40 {
                println!("  … и ещё {}", object_count - 40);
            }

            // Диагностика факелов (порт `TorchPlacement`).
            let torches = ok_render::torch::build(&world, &kwd);
            println!("Факелы: {}", torches.len());
            for torch in torches.iter().take(12) {
                println!(
                    "  \"{}\" pos=({:.3}, {:.3}, {:.3}) rot={:.3}",
                    torch.model,
                    torch.position[0],
                    torch.position[1],
                    torch.position[2],
                    torch.rotation
                );
            }
            if torches.len() > 12 {
                println!("  … и ещё {}", torches.len() - 12);
            }

            // Диагностика воды/лавы: координаты для проверки рендера.
            if let Some(terrains) = &kwd.terrain_tiles {
                for terrain in terrains.values() {
                    if !terrain.has_flag(
                        ok_assets::kwd::terrain::terrain_flag::CONSTRUCTION_TYPE_WATER,
                    ) {
                        continue;
                    }
                    let tiles: Vec<(u16, u16)> = world
                        .tiles
                        .iter()
                        .filter(|tile| tile.terrain_id == terrain.terrain_id)
                        .map(|tile| (tile.x, tile.y))
                        .collect();
                    println!(
                        "  вода/лава terrain {} \"{}\": {} тайлов, например {:?}",
                        terrain.terrain_id,
                        terrain.name,
                        tiles.len(),
                        &tiles[..tiles.len().min(8)]
                    );
                    if let Some(top) = &terrain.top_resource {
                        println!(
                            "    top: \"{}\" type={:?} flags=0x{:X}",
                            top.name, top.r#type, top.flags
                        );
                    }
                }
            }
        }
        None => eprintln!("Мир не построился (World::new вернул None)"),
    }
    if let Some(objects) = &kwd.objects {
        println!("Объекты ({}):", objects.len());
        for object in objects.values().take(8) {
            println!(
                "  id {: >2} \"{}\" flags=0x{:X}",
                object.object_id, object.name, object.flags
            );
        }
        for id in [13u8, 49, 50, 51, 86, 88, 96, 109, 116, 117] {
            if let Some(object) = objects.get(&id) {
                let res = |r: &Option<ok_assets::kwd::art::ArtResource>| {
                    match r {
                        Some(r) => format!(
                            "\"{}\" type={:?} flags=0x{:X} data={:?}",
                            r.name, r.r#type, r.flags, r.data
                        ),
                        None => "-".to_string(),
                    }
                };
                println!(
                    "  спец. объект {: >3} \"{}\" flags=0x{:X} hp={} start_state={} mesh={}",
                    object.object_id,
                    object.name,
                    object.flags,
                    object.hp,
                    object.start_state,
                    res(&object.mesh_resource)
                );
                for (i, r) in object.additional_resources.iter().enumerate() {
                    println!("    доп. ресурс {}: {}", i + 1, res(&Some(r.clone())));
                }
            }
        }
    }
    if let Some(players) = &kwd.players {
        println!("Игроки ({}):", players.len());
        for player in players.values() {
            println!(
                "  id {: >2} \"{}\" золото={} ИИ={}",
                player.player_id, player.name, player.starting_gold, player.ai
            );
        }
    }
    if let Some(creatures) = &kwd.creatures {
        use ok_assets::kwd::creatures::{creature_flag, animation_type};
        println!("Существа ({}):", creatures.len());
        for (shown, creature) in creatures.values().enumerate() {
            if shown >= 6 {
                println!("  … и ещё {}", creatures.len() - shown);
                break;
            }
            let mut anims = 0;
            for kind in 0..48u8 {
                if creature.animation(kind).is_some() {
                    anims += 1;
                }
            }
            println!(
                "  id {: >2} \"{}\" hp={} speed={:.2} pay={} анимаций={} flags=[{}{}{}]",
                creature.creature_id,
                creature.name,
                creature.attributes.hp,
                creature.attributes.speed,
                creature.attributes.pay,
                anims,
                if creature.has_flag(creature_flag::IS_WORKER) { "worker " } else { "" },
                if creature.has_flag(creature_flag::IS_EVIL) { "evil " } else { "" },
                if creature.has_flag(creature_flag::AVAILABLE_VIA_PORTAL) { "portal" } else { "" },
            );
        }
        // Порт логики imp/dwarf из readCreatures
        let imp = creatures.values().find(|c| {
            c.has_flag(creature_flag::IS_WORKER) && c.has_flag(creature_flag::IS_EVIL)
        });
        let dwarf = creatures.values().find(|c| {
            c.has_flag(creature_flag::IS_WORKER) && !c.has_flag(creature_flag::IS_EVIL)
        });
        if let Some(imp) = imp {
            println!(
                "  Imp: \"{}\" (walk={:?})",
                imp.name,
                imp.animation(animation_type::WALK).map(|a| a.name.clone())
            );
        }
        if let Some(dwarf) = dwarf {
            println!("  Dwarf (геройский worker): \"{}\"", dwarf.name);
        }
    }
    if let Some(things) = &kwd.things {
        use ok_assets::kwd::things::Thing;
        for thing in things {
            if let Thing::Camera(cam) = thing {
                println!(
                    "Камера: id={} pos=({:.2},{:.2},{:.2}) viewDist={:.2} zoom={:.2} lens={:.2} yaw={} pitch={} roll={} flags=0x{:X}",
                    cam.id,
                    cam.position[0], cam.position[1], cam.position[2],
                    cam.view_distance_value, cam.zoom_value, cam.lens_value,
                    cam.angle_yaw, cam.angle_pitch, cam.angle_roll, cam.flags
                );
            }
        }
        let mut counts: std::collections::BTreeMap<&'static str, usize> = Default::default();
        for thing in things {
            let name = match thing {
                Thing::Object(_) => "Object",
                Thing::Trap(_) => "Trap",
                Thing::Door(_) => "Door",
                Thing::ActionPoint(_) => "ActionPoint",
                Thing::NeutralCreature(_) => "NeutralCreature",
                Thing::GoodCreature(_) => "GoodCreature",
                Thing::KeeperCreature(_) => "KeeperCreature",
                Thing::HeroParty(_) => "HeroParty",
                Thing::DeadBody(_) => "DeadBody",
                Thing::EffectGenerator(_) => "EffectGenerator",
                Thing::Room(_) => "Room",
                Thing::Camera(_) => "Camera",
                Thing::Unsupported { .. } => "Unsupported",
            };
            *counts.entry(name).or_insert(0) += 1;
        }
        println!("Вещи ({}): {:?}", things.len(), counts);
        let mut shown = 0;
        for thing in things {
            if let Thing::ActionPoint(ap) = thing {
                if shown < 5 {
                    println!(
                        "  AP#{} \"{}\" ({},{})-({},{})",
                        ap.id, ap.name, ap.start_x, ap.start_y, ap.end_x, ap.end_y
                    );
                    shown += 1;
                }
            }
        }
        for thing in things {
            if let Thing::Object(obj) = thing {
                println!(
                    "  Object id={} player={} pos=({},{}) money={} spell={} trigger={}",
                    obj.object_id,
                    obj.player_id,
                    obj.pos_x,
                    obj.pos_y,
                    obj.money_amount,
                    obj.keeper_spell_id,
                    obj.trigger_id
                );
            }
        }
    }
    println!(
        "Каталоги: shots={:?} doors={:?} traps={:?} creatureSpells={:?} effects={:?} effectElements={:?} keeperSpells={:?} переменных={}",
        kwd.shots.as_ref().map(|m| m.len()),
        kwd.doors.as_ref().map(|m| m.len()),
        kwd.traps.as_ref().map(|m| m.len()),
        kwd.creature_spells.as_ref().map(|m| m.len()),
        kwd.effects.as_ref().map(|m| m.len()),
        kwd.effect_elements.as_ref().map(|m| m.len()),
        kwd.keeper_spells.as_ref().map(|m| m.len()),
        kwd.vars.variables.len()
            + kwd.vars.availabilities.len()
            + kwd.vars.research_order.len()
            + kwd.vars.sacrifices.len()
            + kwd.vars.creature_statistics.values().map(|m| m.len()).sum::<usize>()
    );
    if let Some(triggers) = &kwd.triggers {        use ok_assets::kwd::triggers::Trigger;
        let generics = triggers
            .iter()
            .filter(|t| matches!(t, Trigger::Generic(_)))
            .count();
        let actions = triggers
            .iter()
            .filter(|t| matches!(t, Trigger::Action(_)))
            .count();
        println!(
            "Триггеры: {} (условий: {}, действий: {})",
            triggers.len(),
            generics,
            actions
        );
        let mut shown = 0;
        for trigger in triggers {
            if let Trigger::Action(a) = trigger {
                if shown < 6 {
                    println!(
                        "  действие #{} type={} next={} child={} data={:?}",
                        a.common.id, a.action_type, a.common.id_next, a.common.id_child, a.common.data
                    );
                    shown += 1;
                }
            }
        }
    }
    ExitCode::SUCCESS
}

/// Валидация KMF-парсера: все модели из Meshes.WAD.
fn cmd_kmf(wad_path: &Path) -> ExitCode {
    let wad = match WadFile::open(wad_path) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("Не удалось открыть {}: {e}", wad_path.display());
            return ExitCode::FAILURE;
        }
    };
    // Фильтр имён (опционально): openkeeper-rs kmf <wad> <подстрока>
    let name_filter = std::env::args().nth(3);
    let mut meshes = 0;
    let mut anims = 0;
    let mut grops = 0;
    let mut errors = 0;
    let mut total_tris = 0u64;
    let mut total_verts = 0u64;
    let mut example = None;
    for name in wad.wad_file_entries() {
        if !name.to_lowercase().ends_with(".kmf") {
            continue;
        }
        if let Some(f) = &name_filter {
            if !name.to_lowercase().contains(&f.to_lowercase()) {
                continue;
            }
        }
        let data = match wad.get_file_data(name) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("  ОШИБКА извлечения {name}: {e}");
                errors += 1;
                continue;
            }
        };
        match ok_assets::kmf::KmfFile::parse(&data) {
            Ok(kmf) => {
                if name_filter.is_some() {
                    if let Some(anim) = &kmf.anim {
                        let frames = anim.frames;
                        let mut sample = vec![0usize];
                        if frames > 1 {
                            sample = vec![0, frames as usize / 4, frames as usize / 2, frames as usize * 3 / 4, frames as usize - 1];
                        }
                        for frame in sample {
                            let base = frame.min(frames.saturating_sub(1) as usize);
                            let chunk = base >> 7;
                            let local = (base & 0x7f) as f32;
                            let mut min = [f32::MAX; 3];
                            let mut max = [f32::MIN; 3];
                            for sprite in &anim.sprites {
                                if sprite.triangles.first().map(|t| t.is_empty()).unwrap_or(true) {
                                    continue;
                                }
                                for vertex in &sprite.vertices {
                                    let Some(&geom_base) = anim.itab.get(chunk).and_then(|c| c.get(vertex.itab_index as usize)) else { continue; };
                                    let Some(offsets) = anim.offsets.get(vertex.itab_index as usize) else { continue; };
                                    let Some(&geom_offset) = offsets.get(base) else { continue; };
                                    let geom_index = geom_base as usize + geom_offset as usize;
                                    let Some(g0) = anim.geometries.get(geom_index).copied().flatten() else { continue; };
                                    // None — порт null-элемента Java (NPE у эталона).
                                    let g1 = anim.geometries.get(geom_index + 1).copied().flatten().unwrap_or(g0);
                                    let span = g1.frame_base as f32 - g0.frame_base as f32;
                                    let factor = if span > 0.0 { ((local - g0.frame_base as f32) / span).clamp(0.0, 1.0) } else { 0.0 };
                                    let c = [0, 1, 2].map(|i| g0.geometry[i] + (g1.geometry[i] - g0.geometry[i]) * factor);
                                    let p = [c[0], -c[2], c[1]];
                                    for i in 0..3 {
                                        min[i] = min[i].min(p[i]);
                                        max[i] = max[i].max(p[i]);
                                    }
                                }
                            }
                            eprintln!(
                                "{name}: Anim кадр {frame}: bbox min=({:.3},{:.3},{:.3}) max=({:.3},{:.3},{:.3})",
                                min[0], min[1], min[2], max[0], max[1], max[2]
                            );
                        }
                        eprintln!(
                            "{name}: Anim кадров={} спрайтов={} материалов={} frame_factor={} pos=({:.3},{:.3},{:.3})",
                            anim.frames, anim.sprs_count, kmf.materials.len(), anim.frame_factor_function,
                            anim.pos[0], anim.pos[1], anim.pos[2]
                        );
                    }
                    if let Some(mesh) = &kmf.mesh {
                        let mut min = [f32::MAX; 3];
                        let mut max = [f32::MIN; 3];
                        for g in &mesh.geoms {
                            for i in 0..3 {
                                min[i] = min[i].min(g[i]);
                                max[i] = max[i].max(g[i]);
                            }
                        }
                        eprintln!(
                            "{name}: bbox min=({:.3},{:.3},{:.3}) max=({:.3},{:.3},{:.3}) scale={:.3} pos=({:.3},{:.3},{:.3}) спрайтов={} материалов={}",
                            min[0], min[1], min[2], max[0], max[1], max[2],
                            mesh.scale, mesh.pos[0], mesh.pos[1], mesh.pos[2],
                            mesh.sprs_count, kmf.materials.len()
                        );
                        for m in &kmf.materials {
                            eprintln!(
                                "  материал: tex={:?} br={:.2} flag=0x{:X}",
                                m.textures, m.brightness, m.flag
                            );
                        }
                        // Геометрия LOD0 в плоскости X/Z: есть ли треугольники в центре.
                        for (si, sprite) in mesh.sprites.iter().enumerate() {
                            eprintln!(
                                "  спрайт {}: материал={} вершин={} LOD={}",
                                si,
                                sprite.material_index,
                                sprite.vertices.len(),
                                sprite.triangles.len()
                            );
                            for (vi, v) in sprite.vertices.iter().take(6).enumerate() {
                                if let Some(g) = mesh.geoms.get(v.geom_index as usize) {
                                    eprintln!(
                                        "    v{}: geom={} raw=({:.3},{:.3},{:.3}) uv=({},{})",
                                        vi, v.geom_index, g[0], g[1], g[2], v.uv.u, v.uv.v
                                    );
                                }
                            }
                            let Some(tris) = sprite.triangles.first() else { continue };
                            let mut min_r = f32::MAX;
                            let mut center_tris = 0usize;
                            for t in tris {
                                let mut p = [[0.0f32; 2]; 3];
                                for (k, idx) in t.indices.iter().enumerate() {
                                    // Индекс треугольника → вершина спрайта → geom.
                                    let Some(vertex) = sprite.vertices.get(*idx as usize) else { continue };
                                    let Some(g) = mesh.geoms.get(vertex.geom_index as usize) else { continue };
                                    // jME: x = raw.x, z = raw.y (y = -raw.z — высота).
                                    p[k] = [g[0], g[1]];
                                    let r = (g[0] * g[0] + g[1] * g[1]).sqrt();
                                    min_r = min_r.min(r);
                                }
                                let d = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1])
                                    - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
                                if d.abs() > 1e-6 {
                                    let a = ((p[1][0]) * (p[2][1]) - (p[2][0]) * (p[1][1])) / d;
                                    let b = ((p[2][0]) * (p[0][1]) - (p[0][0]) * (p[2][1])) / d;
                                    let c = 1.0 - a - b;
                                    if a >= 0.0 && b >= 0.0 && c >= 0.0 {
                                        center_tris += 1;
                                    }
                                }
                            }
                            eprintln!(
                                "  спрайт {}: LOD0 треугольников={} min_r={:.3} треугольников_через_центр={}",
                                si, tris.len(), min_r, center_tris
                            );
                        }
                    }
                }
                let mut tris = 0u64;
                let mut verts = 0u64;
                match kmf.r#type {
                    Some(ok_assets::kmf::KmfType::Mesh) => {
                        meshes += 1;
                        if let Some(mesh) = &kmf.mesh {
                            for sprite in &mesh.sprites {
                                for lod in &sprite.triangles {
                                    tris += lod.len() as u64;
                                }
                                verts += sprite.vertices.len() as u64;
                            }
                        }
                    }
                    Some(ok_assets::kmf::KmfType::Anim) => {
                        anims += 1;
                        if let Some(anim) = &kmf.anim {
                            for sprite in &anim.sprites {
                                for lod in &sprite.triangles {
                                    tris += lod.len() as u64;
                                }
                                verts += sprite.vertices.len() as u64;
                            }
                        }
                    }
                    _ => grops += 1,
                }
                total_tris += tris;
                total_verts += verts;
                if example.is_none() {
                    if let Some(mesh) = kmf.mesh.as_ref() {
                    let first_geom = mesh.geoms.first().map(|g| format!("({:.3},{:.3},{:.3})", g[0], g[1], g[2])).unwrap_or("-".into());
                    example = Some(format!(
                        "{name}: материалов={} геометрий={} спрайтов={} трис={verts} scale={:.3} pos=({:.2},{:.2},{:.2}) geom0={first_geom}",
                        kmf.materials.len(),
                        mesh.geom_count,
                        mesh.sprs_count,
                        mesh.scale,
                        mesh.pos[0], mesh.pos[1], mesh.pos[2],
                    ));
                    }
                }
            }
            Err(e) => {
                eprintln!("  ОШИБКА разбора {name}: {e} (длина данных {})", data.len());
                errors += 1;
            }
        }
    }
    println!(
        "KMF из {}: anims={anims} meshes={meshes} grops={grops} ошибок={errors} треугольников={total_tris} вершин={total_verts}",
        wad_path.display()
    );
    if let Some(ex) = example {
        println!("  пример: {ex}");
    }
    if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Сохранить текстуру в PNG (packed int -> RGBA).
fn write_png(path: &Path, width: u32, height: u32, pixels: &[u32]) -> Result<(), Box<dyn std::error::Error>> {
    use std::fs::File;
    use std::io::BufWriter;

    let file = File::create(path)?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    let mut rgba = vec![0u8; pixels.len() * 4];
    for (i, p) in pixels.iter().enumerate() {
        rgba[i * 4] = (p >> 16) as u8; // R
        rgba[i * 4 + 1] = (p >> 8) as u8; // G
        rgba[i * 4 + 2] = *p as u8; // B
        rgba[i * 4 + 3] = (p >> 24) as u8; // A
    }
    writer.write_image_data(&rgba)?;
    Ok(())
}

/// Валидация DCT-декодера: декодировать текстуры из EngineTextures.
///
/// `hash_only`: печатать `HASH <имя> <хеш>` в формате Java-эталона и не
/// сохранять PNG (для полной сверки всех текстур).
fn cmd_textures(
    dat_path: &Path,
    out_dir: &Path,
    name_filter: Option<&str>,
    hash_only: bool,
) -> ExitCode {
    let textures = match ok_assets::textures::EngineTexturesFile::open(dat_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("Не удалось открыть {}: {e}", dat_path.display());
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{}: {} текстур",
        dat_path.display(),
        textures.entries.len()
    );
    let _ = std::fs::create_dir_all(out_dir);
    let dat_data = match std::fs::read(dat_path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Не удалось прочитать .dat: {e}");
            return ExitCode::FAILURE;
        }
    };

    let mut decoder = ok_assets::textures::Dk2TextureDecoder::new();
    let mut ok_count = 0usize;
    let mut errors = 0usize;
    let mut saved = 0usize;
    let total = textures.entries.len();
    for (i, entry) in textures.entries.iter().enumerate() {
        if let Some(filter) = name_filter {
            if !entry.name.contains(filter) {
                continue;
            }
        }
        if i % 500 == 0 {
            eprintln!("... {}/{}", i, total);
        }
        decoder.current_name = entry.name.clone();
        match textures.decode_texture(&dat_data, entry, &mut decoder) {
            Ok(tex) => {
                ok_count += 1;
                if hash_only {
                    // Хеш как в Java: байты пикселя в порядке массива Java
                    // [R, G, B, A] (Java пишет little-endian значение
                    // R | G<<16 | B<<8 | A<<24), h = h*31 + b.
                    let mut hash = 0i64;
                    for pixel in &tex.pixels {
                        let bytes = [
                            (pixel >> 16) & 0xff,
                            (pixel >> 8) & 0xff,
                            *pixel & 0xff,
                            (pixel >> 24) & 0xff,
                        ];
                        for b in bytes {
                            hash = hash.wrapping_mul(31).wrapping_add(i64::from(b));
                        }
                    }
                    println!("HASH {} {}", entry.name, hash);
                }
                if !hash_only && saved < 100 && tex.width >= 32 && tex.height >= 32 {
                    let safe_name: String = entry
                        .name
                        .chars()
                        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                        .collect();
                    let path = out_dir.join(format!("{safe_name}.png"));
                    if write_png(&path, tex.width, tex.height, &tex.pixels).is_ok() {
                        println!(
                            "  {}: {}x{} alpha={} -> {}",
                            entry.name, tex.width, tex.height, tex.alpha_flag,
                            path.display()
                        );
                        saved += 1;
                    }
                }
            }
            Err(e) => {
                errors += 1;
                if errors < 6 {
                    eprintln!("  ОШИБКА {}: {e}", entry.name);
                }
            }
        }
        let _ = i;
    }
    println!("Декодировано: {ok_count} ок, {errors} ошибок");
    if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Проверка KCS-пути камеры (Paths.WAD).
fn cmd_kcs(path: &Path) -> ExitCode {
    match ok_assets::kcs::KcsFile::open(path) {
        Ok(kcs) => {
            println!("{}: {} записей", path.display(), kcs.entries.len());
            if let Some(first) = kcs.entries.first() {
                println!(
                    "  позиция {:?}, направление {:?}, lens {}, near {}",
                    first.position, first.direction, first.lens, first.near
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Не удалось прочитать {}: {e}", path.display());
            ExitCode::FAILURE
        }
    }
}

/// Проверка таблицы рекордов (HiScores.dat).
fn cmd_hiscores(path: &Path) -> ExitCode {
    match ok_assets::hiscores::HiScoresFile::open(path) {
        Ok(file) => {
            println!("{}: {} записей", path.display(), file.entries.len());
            for entry in file.entries.iter().take(5) {
                println!("  {} — {} ({})", entry.score, entry.name, entry.level);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Не удалось прочитать {}: {e}", path.display());
            ExitCode::FAILURE
        }
    }
}

/// Валидация STR-текстов (проверка кодовой страницы).
fn cmd_str(path: &Path) -> ExitCode {
    let str_file = match ok_assets::str::StrFile::open(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Не удалось прочитать {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };
    println!("{}: {} записей", path.display(), str_file.entries.len());
    let mut shown = 0;
    for (id, text) in &str_file.entries {
        if shown >= 12 {
            break;
        }
        if !text.is_empty() {
            let mut t = text.clone();
            if t.chars().count() > 60 {
                t = t.chars().take(60).collect::<String>() + "…";
            }
            println!("  #{}: {}", id, t.replace('\n', " / "));
            shown += 1;
        }
    }
    ExitCode::SUCCESS
}

/// Список записей SDT-архива (имя, смещение данных, размер).
fn cmd_sdt(path: &Path) -> ExitCode {
    let sdt = match SdtFile::open(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Не удалось прочитать {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };

    let with_data = sdt.iter_entries().count();
    println!(
        "{}: {} записей ({} с данными)",
        path.display(),
        sdt.entries.len(),
        with_data
    );
    for (index, entry) in sdt.entries.iter().enumerate() {
        match entry {
            Some(entry) => println!(
                "  [{index}] {:<16} offset={} size={} header={} rate={} bits={} type={:?} samples={}",
                entry.name,
                entry.data_offset,
                entry.data_size,
                entry.header_size,
                entry.sample_rate,
                entry.bits_per_sample,
                entry.sound_type,
                entry.n_samples
            ),
            None => println!("  [{index}] <blank>"),
        }
    }
    ExitCode::SUCCESS
}

/// Список архивов в *BANK.map.
fn cmd_bankmap(path: &Path) -> ExitCode {
    let map = match BankMapFile::open(path) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("Не удалось прочитать {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };

    println!(
        "{}: {} записей; unknown1={} unknown2=0x{:08X}",
        path.display(),
        map.entries.len(),
        map.unknown1,
        map.unknown2
    );
    for (index, entry) in map.entries.iter().enumerate() {
        let flags: Vec<&str> = entry.flags.iter().map(|f| f.name()).collect();
        println!(
            "  [{index}] {:<24} flags=[{}] handle=0x{:08X} ref={} namePtr=0x{:08X} unused={}",
            entry.name,
            flags.join(","),
            entry.archive_handle,
            entry.ref_count,
            entry.name_ptr,
            entry.unused
        );
    }
    ExitCode::SUCCESS
}

/// Список вложенных записей *SFX.map.
fn cmd_sfxmap(path: &Path) -> ExitCode {
    let map = match ok_assets::sound::SfxMapFile::open(path) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("Не удалось прочитать {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let groups: usize = map.entries.iter().map(|e| e.groups.len()).sum();
    let ees: usize = map
        .entries
        .iter()
        .flat_map(|e| &e.groups)
        .map(|g| g.entries.len())
        .sum();
    let sounds: usize = map
        .entries
        .iter()
        .flat_map(|e| &e.groups)
        .flat_map(|g| &g.entries)
        .map(|ee| ee.sounds.len())
        .sum();
    println!(
        "{}: entries={} groups={} ee={} sounds={}",
        path.display(),
        map.entries.len(),
        groups,
        ees,
        sounds
    );
    for (i, entry) in map.entries.iter().enumerate() {
        println!(
            "  [{i}] groups={} min={} max={} scale={}",
            entry.groups.len(),
            entry.min_distance,
            entry.max_distance,
            entry.scale
        );
        for (j, group) in entry.groups.iter().enumerate() {
            let data: usize = group
                .entries
                .iter()
                .filter_map(|ee| ee.data.as_ref().map(|d| d.len()))
                .sum();
            println!(
                "    group {j}: typeId={} ee={} data={}",
                group.type_id,
                group.entries.len(),
                data
            );
        }
    }
    ExitCode::SUCCESS
}

/// Проверка `.444` loading screen: размеры, alpha, заполненность.
fn cmd_loadingscreen(path: &Path) -> ExitCode {
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Не удалось прочитать {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };
    match ok_assets::textures::LoadingScreenFile::parse(&data) {
        Ok(screen) => {
            let non_zero = screen.image.pixels.iter().filter(|&&p| p != 0).count();
            println!(
                "{}: {}x{} alpha={} пикселей={} ненулевых={}",
                path.display(),
                screen.width,
                screen.height,
                screen.alpha_flag,
                screen.image.pixels.len(),
                non_zero
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Ошибка разбора {}: {e}", path.display());
            ExitCode::FAILURE
        }
    }
}

/// Дерево чанков SoundFont 2.
fn cmd_sf(path: &Path) -> ExitCode {
    let sf = match SfFile::open(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Не удалось прочитать {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };

    println!("{}: SoundFont 2", path.display());
    print_sf_chunk(&sf.chunk, 0);
    ExitCode::SUCCESS
}

fn print_sf_chunk(chunk: &SfChunk, depth: usize) {
    let indent = "  ".repeat(depth);
    let kind = chunk
        .chunk_type
        .map(|t| format!("{t:?}"))
        .unwrap_or_else(|| "-".to_string());
    let subtype = chunk.sub_type.map(|s| s.code()).unwrap_or("?");
    println!(
        "{indent}{subtype} type={kind} size={}{}",
        chunk.size,
        sf_data_summary(&chunk.data)
    );
    for child in chunk.children.values() {
        print_sf_chunk(child, depth + 1);
    }
}

fn sf_data_summary(data: &SfData) -> String {
    match data {
        SfData::None => String::new(),
        SfData::Strings(values) => format!(" strings={values:?}"),
        SfData::Shorts(values) => format!(" shorts={}", values.len()),
        SfData::VersionTags(values) => format!(" versions={values:?}"),
        SfData::PresetHeaders(values) => format!(" presets={}", values.len()),
        SfData::PresetBags(values) => format!(" bags={}", values.len()),
        SfData::ModLists(values) => format!(" mods={}", values.len()),
        SfData::GenLists(values) => format!(" gens={}", values.len()),
        SfData::Insts(values) => format!(" instruments={}", values.len()),
        SfData::InstBags(values) => format!(" bags={}", values.len()),
        SfData::InstModLists(values) => format!(" mods={}", values.len()),
        SfData::InstGenLists(values) => format!(" gens={}", values.len()),
        SfData::Samples(values) => format!(" samples={}", values.len()),
    }
}

/// Валидация BF4-шрифтов: глифы в PNG (16 градаций серого).
fn cmd_bf4(path: &Path, out_dir: &Path) -> ExitCode {
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Не удалось прочитать {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let font = match ok_assets::bf4::Bf4File::parse(&data) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("Ошибка разбора {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let glyphs = font.entries.iter().filter(|e| e.width > 0).count();
    println!("{}: {} глифов", path.display(), glyphs);
    let _ = std::fs::create_dir_all(out_dir);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("font");
    // Сохранить первые 8 глифов одной картинкой-каталожником
    let mut samples = vec![];
    for (i, e) in font.entries.iter().enumerate() {
        if samples.len() >= 8 {
            break;
        }
        if e.width == 0 || e.height == 0 || e.image.is_empty() {
            continue;
        }
        samples.push((i, e));
    }
    if samples.is_empty() {
        return ExitCode::SUCCESS;
    }
    let cell_w = samples.iter().map(|(_, e)| e.width as usize).max().unwrap() + 4;
    let cell_h = samples.iter().map(|(_, e)| e.height as usize).max().unwrap() + 4;
    let mut canvas = vec![0u32; cell_w * samples.len() * cell_h];
    for (col, (_, e)) in samples.iter().enumerate() {
        let ox = col * cell_w + 2;
        for y in 0..e.height as usize {
            for x in 0..e.width as usize {
                let idx = y * (e.width as usize).div_ceil(2) + x / 2;
                let nib = if x % 2 == 0 {
                    e.image.get(idx).map(|b| b >> 4).unwrap_or(0)
                } else {
                    e.image.get(idx).map(|b| b & 0xF).unwrap_or(0)
                } as u32;
                let level = nib * 16 - 1.min(nib); // 0 прозрачно, иначе (c+1)*16-1
                if nib > 0 {
                    let v = (nib + 1) * 16 - 1;
                    canvas[(y + 2) * cell_w + ox + x] =
                        0xFF00_0000 | (v << 16) | (v << 8) | v;
                }
                let _ = level;
            }
        }
    }
    let path = out_dir.join(format!("{stem}_glyphs.png"));
    if write_png(&path, (cell_w * samples.len()) as u32, cell_h as u32, &canvas).is_ok() {
        println!("Каталог глифов: {}", path.display());
    }
    ExitCode::SUCCESS
}

/// Валидация SPR-спрайтов: кадры в PNG.
fn cmd_spr(path: &Path, out_dir: &Path) -> ExitCode {
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Не удалось прочитать {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let spr = match ok_assets::spr::SprFile::parse(&data) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Ошибка разбора {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    };
    println!("{}: {} кадров", path.display(), spr.frames.len());
    let _ = std::fs::create_dir_all(out_dir);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("spr");
    let mut saved = 0;
    for (i, frame) in spr.frames.iter().enumerate() {
        if saved >= 6 {
            break;
        }
        if frame.width == 0 || frame.height == 0 {
            continue;
        }
        let path = out_dir.join(format!("{stem}#{i}.png"));
        // RGBA-байты -> упакованные u32 (write_png ждёт R в битах 16-23)
        let mut packed = Vec::with_capacity(frame.pixels.len() / 4);
        for px in frame.pixels.as_chunks::<4>().0 {
            packed.push(((px[0] as u32) << 16) | ((px[1] as u32) << 8) | px[2] as u32 | ((px[3] as u32) << 24));
        }
        if write_png(&path, frame.width as u32, frame.height as u32, &packed).is_ok() {
            saved += 1;
        }
    }
    println!("Сохранено {saved} кадров в {}", out_dir.display());
    ExitCode::SUCCESS
}

/// Запуск рендера карты: `render <уровень.kwd> [--shot <png> <задержка>] [--look <x> <z>] [--zoom <высота>]`.
#[cfg(windows)]
fn cmd_render(
    kwd_path: &Path,
    config: &Config,
    shot: Option<(String, f32)>,
    look: Option<[f32; 2]>,
    zoom: Option<f32>,
) -> ExitCode {

    let mut kwd = match KwdLevel::load(kwd_path) {
        Ok(k) => k,
        Err(e) => {
            ok_render::report_level_startup_failure(&format!("Не удалось прочитать файл уровня {}: {e}. Проверьте установку DK2.", kwd_path.display()));
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = kwd.load_level_set(&config.dk2_path) {
        ok_render::report_level_startup_failure(&format!("Не удалось загрузить каталоги уровня: {e}. Проверьте установку DK2."));
        return ExitCode::FAILURE;
    }
    if kwd.map.is_none() {
        ok_render::report_level_startup_failure("В уровне нет карты. Проверьте файл уровня и связанный MAP.");
        return ExitCode::FAILURE;
    }

    println!(
        "Запуск рендера: \"{}\" {}×{}",
        kwd.level.as_ref().map(|l| l.name.as_str()).unwrap_or("?"),
        kwd.map.as_ref().unwrap().width,
        kwd.map.as_ref().unwrap().height
    );

    match ok_render::run_world(
        std::sync::Arc::new(kwd),
        config.dk2_path.clone(),
        shot,
        look,
        zoom,
    ) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            ok_render::report_level_startup_failure(&error);
            ExitCode::FAILURE
        }
    }
}

fn cmd_list(wad_path: &Path) -> ExitCode {
    let wad = match WadFile::open(wad_path) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("Не удалось открыть {}: {e}", wad_path.display());
            return ExitCode::FAILURE;
        }
    };
    println!("{}: {} записей", wad_path.display(), wad.wad_file_entry_count());
    for name in wad.wad_file_entries() {
        let entry = wad.entry(name).unwrap();
        println!(
            "  offset={: >10} csize={: >9} size={: >9} {}",
            entry.offset, entry.compressed_size, entry.size, name
        );
    }
    ExitCode::SUCCESS
}

fn cmd_extract(wad_path: &Path, name: &str, out: &Path) -> ExitCode {
    let wad = match WadFile::open(wad_path) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("Не удалось открыть {}: {e}", wad_path.display());
            return ExitCode::FAILURE;
        }
    };
    match wad.get_file_data(name) {
        Ok(data) => {
            if let Some(parent) = out.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match std::fs::write(out, &data) {
                Ok(_) => {
                    println!("{} -> {} ({} байт)", name, out.display(), data.len());
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("Не удалось записать {}: {e}", out.display());
                    ExitCode::FAILURE
                }
            }
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_extract_all(wad_path: &Path, dir: &Path) -> ExitCode {
    let wad = match WadFile::open(wad_path) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("Не удалось открыть {}: {e}", wad_path.display());
            return ExitCode::FAILURE;
        }
    };
    match wad.extract_all(dir) {
        Ok(_) => {
            println!(
                "Извлечено {} файлов в {}",
                wad.wad_file_entry_count(),
                dir.display()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Ошибка извлечения: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;

    #[test]
    fn java_setup_file_supplies_a_previously_selected_dk2_directory() {
        let directory = env::temp_dir().join(format!("ok-java-setup-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let settings = directory.join("openkeeper.properties");
        std::fs::write(&settings, "#jME3 AppSettings\nDungeonKeeperIIFolder(string)=My DK2\\u0021\n").unwrap();
        assert_eq!(saved_java_dk2_path(&directory), Some(directory.join("My DK2!")));
        std::fs::write(&settings, "DungeonKeeperIIFolder(string)=\n").unwrap();
        assert_eq!(saved_java_dk2_path(&directory), None);
        let _ = std::fs::remove_dir_all(directory);
    }
}

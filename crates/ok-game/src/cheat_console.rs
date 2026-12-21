//! Порт консоли читов и `CheatState`/`CheatController`/`GameConsole`:
//! ввод кодов, разбор команд консоли и их исполнение на мире.
//!
//! Читы набираются как фразы (`show me the money`), консоль (F11) понимает
//! команды `add_gold`, `add_mana`, `spawn_creature`, `spawn_imps` и простые
//! (`payday`, `level_max`, `win_level`, ...). Результат каждой команды —
//! [`CheatOutcome`], который окно показывает в консоли.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::{catalog::room_flag, KwdFile};

use crate::keeper::KEEPER1_ID;
use crate::researchable::ResearchableType;
use crate::world::{SpawnKind, World, WorldCreatureId};

/// Меньше 1 существа не спавнится (`GameConsole.spawnCreature`).
pub const MIN_SPAWN_AMOUNT: i32 = 1;

/// `CheatState.CheatType`: фраза и действие.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheatType {
    Money,
    Mana,
    LevelMax,
    UnlockRooms,
    UnlockSpells,
    UnlockDoorsTraps,
    RemoveFow,
    ResetFow,
    PayDay,
    LooseLevel,
    WinLevel,
    Jackpot,
}

impl CheatType {
    /// Все читы в порядке объявления Java.
    pub const ALL: [CheatType; 12] = [
        Self::Money,
        Self::Mana,
        Self::LevelMax,
        Self::UnlockRooms,
        Self::UnlockSpells,
        Self::UnlockDoorsTraps,
        Self::RemoveFow,
        Self::ResetFow,
        Self::PayDay,
        Self::LooseLevel,
        Self::WinLevel,
        Self::Jackpot,
    ];

    /// `getMessage`: фраза чита.
    pub const fn message(self) -> &'static str {
        match self {
            Self::Money => "show me the money",
            Self::Mana => "ha ha thisaway ha ha thataway",
            Self::LevelMax => "feel the power",
            Self::UnlockRooms => "this is my church",
            Self::UnlockSpells => "i believe its magic",
            Self::UnlockDoorsTraps => "fit the best",
            Self::RemoveFow => "now the rain has gone",
            Self::ResetFow => "now the rain has come back",
            Self::PayDay => "show me the wages",
            Self::LooseLevel => "fear the reaper",
            Self::WinLevel => "do not fear the reaper",
            Self::Jackpot => "disco inferno",
        }
    }

    /// `getCheatType`: точное совпадение фразы.
    pub fn from_message(message: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|cheat| cheat.message() == message)
    }

    /// `hasCheat`: введённое — начало хоть одной фразы (ещё не ошибка).
    pub fn is_prefix(message: &str) -> bool {
        Self::ALL
            .into_iter()
            .any(|cheat| cheat.message().starts_with(message))
    }
}

/// Наборщик читов (`CheatState.onKeyEvent`): копит символы, пока ввод
/// остаётся началом фразы; точная фраза исполняется и набор сбрасывается.
#[derive(Debug, Default, Clone)]
pub struct CheatTyping {
    entered: String,
}

impl CheatTyping {
    /// Нажатие символа: `Some(cheat)` — чит распознан; `None` — продолжаем
    /// или набор уже сброшен (неверная строка).
    pub fn press(&mut self, character: char) -> Option<CheatType> {
        if character == '\0' {
            return None;
        }
        self.entered.push(character);
        if let Some(cheat) = CheatType::from_message(&self.entered) {
            self.entered.clear();
            return Some(cheat);
        }
        if !CheatType::is_prefix(&self.entered) {
            // `setEnabled(false)`: режим читов закрыт, ввод сброшен.
            self.entered.clear();
        }
        None
    }

    /// Введённое пока (для отладки/лога).
    pub fn entered(&self) -> &str {
        &self.entered
    }
}

/// Command names registered by Java GameConsole. Creature-name arguments
/// are registered as complete strings rather than as unrelated words.
const COMPLETABLE_COMMANDS: &[&str] = &[
    "clear", "exit", "help", "loose_level", "level_max", "payday",
    "unlock_rooms", "unlock_spells", "unlock_doors_traps", "remove_fow",
    "reset_fow", "win_level", "jackpot", "add_gold", "add_mana", "spawn_imps",
];

/// Команда консоли (`GameConsole`): простые и с параметрами.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleCommand {
    Clear,
    Exit,
    Help,
    LooseLevel,
    LevelMax,
    PayDay,
    UnlockRooms,
    UnlockSpells,
    UnlockDoorsTraps,
    RemoveFow,
    ResetFow,
    WinLevel,
    Jackpot,
    AddGold(i32),
    AddMana(i32),
    SpawnCreature { name: String, level: i32, amount: i32 },
    SpawnImps { level: i32, amount: i32 },
}

/// Ошибка разбора/исполнения команды консоли (`outputError`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleError {
    /// Команда неизвестна.
    NotSupported,
    /// Параметрической команде не хватает аргументов.
    NeedsParameter,
    /// Первый параметр не число.
    NotANumber,
    /// Строка имени существа не найдена в каталоге.
    UnknownCreature(String),
    /// Количество меньше 1.
    AmountTooSmall,
    /// No eligible started Gamble task, or a winner already exists.
    JackpotUnavailable,
    /// Неверная форма команды с параметрами.
    Usage(&'static str),
}

impl ConsoleError {
    /// Текст, который Java печатает в консоль.
    pub fn message(&self) -> String {
        match self {
            Self::NotSupported => "Not supported".to_string(),
            Self::NeedsParameter => "This command needs at least one parameter".to_string(),
            Self::NotANumber => "First parameter must be a number!".to_string(),
            Self::UnknownCreature(name) => format!("Creature {name} doesn't exist"),
            Self::AmountTooSmall => "Amount must be at least 1!".to_string(),
            Self::JackpotUnavailable => "No gambler could hit the jackpot".to_string(),
            Self::Usage(usage) => format!("Usage: {usage}"),
        }
    }
}

/// Разбор строки консоли: имя команды и аргументы через пробелы.
pub fn parse_console_line(line: &str) -> Vec<&str> {
    line.split_whitespace().collect()
}

/// Разобрать команду консоли по имени и аргументам
/// (`ConsoleCommands` + `GameConsole.SimpleCommand`/`ParameterCommand`).
pub fn parse_console_command(args: &[&str]) -> Result<ConsoleCommand, ConsoleError> {
    let Some((name, rest)) = args.split_first() else {
        return Err(ConsoleError::NotSupported);
    };
    let name = name.to_ascii_lowercase();
    let number = |value: Option<&&str>| -> Result<i32, ConsoleError> {
        value
            .ok_or(ConsoleError::NotANumber)?
            .parse::<i32>()
            .map_err(|_| ConsoleError::NotANumber)
    };
    Ok(match name.as_str() {
        "clear" => ConsoleCommand::Clear,
        "exit" => ConsoleCommand::Exit,
        "help" => ConsoleCommand::Help,
        "loose_level" => ConsoleCommand::LooseLevel,
        "level_max" => ConsoleCommand::LevelMax,
        "payday" => ConsoleCommand::PayDay,
        "unlock_rooms" => ConsoleCommand::UnlockRooms,
        "unlock_spells" => ConsoleCommand::UnlockSpells,
        "unlock_doors_traps" => ConsoleCommand::UnlockDoorsTraps,
        "remove_fow" => ConsoleCommand::RemoveFow,
        "reset_fow" => ConsoleCommand::ResetFow,
        "win_level" => ConsoleCommand::WinLevel,
        "jackpot" => ConsoleCommand::Jackpot,
        "add_gold" => {
            if rest.is_empty() {
                return Err(ConsoleError::NeedsParameter);
            }
            ConsoleCommand::AddGold(number(rest.first())?)
        }
        "add_mana" => {
            if rest.is_empty() {
                return Err(ConsoleError::NeedsParameter);
            }
            ConsoleCommand::AddMana(number(rest.first())?)
        }
        "spawn_imps" => {
            let level = rest.first().map_or(Ok(1), |v| {
                v.parse::<i32>().map_err(|_| ConsoleError::Usage("spawn_imps [level] [amount]"))
            })?;
            let amount = rest.get(1).map_or(Ok(1), |v| {
                v.parse::<i32>().map_err(|_| ConsoleError::Usage("spawn_imps [level] [amount]"))
            })?;
            ConsoleCommand::SpawnImps { level, amount }
        }
        "spawn_creature" => {
            // Автодополнение Java регистрирует `spawn_creature <имя>` одной
            // командой: имя идёт вторым словом, после него уровень и число.
            let Some(first) = rest.first() else {
                return Err(ConsoleError::NeedsParameter);
            };
            let name = first.replace('_', " ");
            let level = rest
                .get(1)
                .map_or(Ok(1), |v| v.parse::<i32>().map_err(|_| {
                    ConsoleError::Usage("spawn_creature <name> [level] [amount]")
                }))?;
            let amount = rest
                .get(2)
                .map_or(Ok(1), |v| v.parse::<i32>().map_err(|_| {
                    ConsoleError::Usage("spawn_creature <name> [level] [amount]")
                }))?;
            ConsoleCommand::SpawnCreature { name, level, amount }
        }
        _ => return Err(ConsoleError::NotSupported),
    })
}

/// Что исполнилось: для консоли и для побочных действий окна.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheatOutcome {
    /// Чит выполнен (часть может быть не реализована в порте).
    Executed(CheatType),
    /// Консоль: очистить вывод.
    Cleared,
    /// Консоль: закрыть.
    Closed,
    /// Консоль: показать справку.
    Help,
    /// Существо создано: id вида, уровень и сколько.
    SpawnedCreature { creature_id: i16, level: i32, amount: i32 },
    /// Ошибка ввода/исполнения.
    Error(ConsoleError),
}

/// Owned console input. The echo and outcome are delivered together in
/// simulation order (so e.g. clear cannot overtake a pending command).
#[derive(Debug, Clone)]
pub struct ConsoleSubmission {
    session: u64,
    line: String,
    command: Result<ConsoleCommand, ConsoleError>,
}

impl ConsoleSubmission {
    pub(crate) fn execute(self, world: &mut World, kwd: &KwdFile) -> ConsoleReply {
        let outcome = match self.command {
            Ok(command) => execute_console(world, kwd, command),
            Err(error) => CheatOutcome::Error(error),
        };
        ConsoleReply { session: self.session, line: self.line, outcome }
    }
}

#[derive(Debug)]
pub struct ConsoleReply {
    session: u64,
    line: String,
    outcome: CheatOutcome,
}

/// Состояние консоли: открыта ли и буфер ввода.
#[derive(Debug, Default, Clone)]
pub struct ConsoleState {
    open: bool,
    session: u64,
    exit_pending: bool,
    welcome_shown: bool,
    input: String,
    /// Строки вывода (как `console.output`).
    output: Vec<String>,
}

impl ConsoleState {
    /// F11 (`ConsoleState.KEY`) переключает консоль; в Java открытая консоль
    /// выключает `PlayerInteractionState`.
    pub fn toggle(&mut self) -> bool {
        self.open = !self.open;
        if self.open {
            self.session = self.session.wrapping_add(1);
            self.exit_pending = false;
            if !self.welcome_shown {
                self.output.push(help_text());
                self.welcome_shown = true;
            }
        } else {
            self.input.clear();
        }
        self.open
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn input(&self) -> &str {
        &self.input
    }

    pub fn push_char(&mut self, character: char) {
        if self.open && character != '\0' {
            self.input.push(character);
        }
    }

    pub fn backspace(&mut self) {
        self.input.pop();
    }

    /// Complete registered names, then the creature argument for spawn.
    /// Do not overwrite a pasted argument (level, count or gold amount).
    pub fn complete(&mut self, kwd: &KwdFile) {
        if !self.open {
            return;
        }
        let input = self.input.trim_start().to_lowercase();
        let mut candidates = COMPLETABLE_COMMANDS.iter().map(|command| (*command).to_owned())
            .chain(kwd.creatures.iter().flat_map(|creatures| creatures.values()).map(|creature| {
                format!("spawn_creature {}", creature.name.to_lowercase().replace(' ', "_"))
            }))
            .filter(|name| name.starts_with(&input)).collect::<Vec<_>>();
        candidates.sort_unstable();
        candidates.dedup();
        let Some(first) = candidates.first() else { return };
        if candidates.len() == 1 {
            self.input = format!("{first} ");
            return;
        }
        let last = candidates.last().expect("nonempty candidates");
        let common_bytes = first.chars().zip(last.chars())
            .take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum::<usize>();
        if common_bytes > input.len() {
            self.input = first[..common_bytes].to_owned();
        } else {
            self.output.extend(candidates);
        }
    }

    /// Drain Enter on the UI thread without touching game state.
    pub fn take_submission(&mut self) -> Option<ConsoleSubmission> {
        if !self.open || self.exit_pending {
            return None;
        }
        let line = std::mem::take(&mut self.input);
        let command = parse_console_command(&parse_console_line(&line));
        self.exit_pending = matches!(command, Ok(ConsoleCommand::Exit));
        Some(ConsoleSubmission { session: self.session, line, command })
    }

    pub fn accept_result(&mut self, reply: ConsoleReply) -> CheatOutcome {
        let ConsoleReply { session, line, outcome } = reply;
        self.output.push(format!("> {line}"));
        match &outcome {
            CheatOutcome::Error(error) => self.output.push(error.message()),
            CheatOutcome::Executed(cheat) => {
                self.output.push(format!("Executed cheat {cheat:?}"))
            }
            CheatOutcome::Help => self.output.push(help_text()),
            CheatOutcome::SpawnedCreature {
                creature_id,
                level,
                amount,
            } => self.output.push(format!(
                "Spawned {amount} of creature {creature_id} at level {level}"
            )),
            CheatOutcome::Cleared => self.output.clear(),
            CheatOutcome::Closed if session == self.session => {
                self.open = false;
                self.exit_pending = false;
                self.input.clear();
            }
            CheatOutcome::Closed => {}
        }
        outcome
    }

    /// Строки вывода консоли.
    pub fn output(&self) -> &[String] {
        &self.output
    }
}

/// Текст справки (`GameConsole.showHelpMessage`, без списка существ).
pub fn help_text() -> String {
    "##########################################\n\
     ### You can use the following commands ###\n\
     ###      Use TAB for autocomplete      ###\n\
     ##########################################\n\
     \x20   clear\n\
     \x20   exit\n\
     \x20   help\n\
     \x20   loose_level\n\
     \x20   level_max\n\
     \x20   payday\n\
     \x20   unlock_rooms\n\
     \x20   unlock_spells\n\
     \x20   unlock_doors_traps\n\
     \x20   remove_fow\n\
     \x20   reset_fow\n\
     \x20   win_level\n\
     \x20   jackpot\n\
     \x20   add_gold <amount>\n\
     \x20   add_mana <amount>\n\
     \x20   spawn_creature <name> [level] [amount]\n\
     \x20   spawn_imps [level] [amount]\n\
     ##########################################"
        .to_string()
}

/// Исполнить команду консоли (`GameConsole.execute` -> `CheatController`).
pub fn execute_console(world: &mut World, kwd: &KwdFile, command: ConsoleCommand) -> CheatOutcome {
    match command {
        ConsoleCommand::Clear => CheatOutcome::Cleared,
        ConsoleCommand::Exit => CheatOutcome::Closed,
        ConsoleCommand::Help => CheatOutcome::Help,
        ConsoleCommand::LooseLevel => CheatOutcome::Executed(CheatType::LooseLevel),
        ConsoleCommand::LevelMax => {
            execute_cheat(world, kwd, CheatType::LevelMax);
            CheatOutcome::Executed(CheatType::LevelMax)
        }
        ConsoleCommand::PayDay => {
            execute_cheat(world, kwd, CheatType::PayDay);
            CheatOutcome::Executed(CheatType::PayDay)
        }
        ConsoleCommand::UnlockRooms | ConsoleCommand::UnlockSpells | ConsoleCommand::UnlockDoorsTraps => {
            let cheat = match command {
                ConsoleCommand::UnlockRooms => CheatType::UnlockRooms,
                ConsoleCommand::UnlockSpells => CheatType::UnlockSpells,
                _ => CheatType::UnlockDoorsTraps,
            };
            execute_cheat(world, kwd, cheat);
            CheatOutcome::Executed(cheat)
        }
        ConsoleCommand::RemoveFow => {
            execute_cheat(world, kwd, CheatType::RemoveFow);
            CheatOutcome::Executed(CheatType::RemoveFow)
        }
        ConsoleCommand::ResetFow => {
            execute_cheat(world, kwd, CheatType::ResetFow);
            CheatOutcome::Executed(CheatType::ResetFow)
        }
        ConsoleCommand::WinLevel => {
            execute_cheat(world, kwd, CheatType::WinLevel);
            CheatOutcome::Executed(CheatType::WinLevel)
        }
        ConsoleCommand::Jackpot => {
            if world.force_casino_jackpot(kwd, LOCAL_PLAYER) {
                CheatOutcome::Executed(CheatType::Jackpot)
            } else {
                CheatOutcome::Error(ConsoleError::JackpotUnavailable)
            }
        }
        ConsoleCommand::AddGold(amount) => {
            execute_cheat_amount(world, kwd, CheatType::Money, amount);
            CheatOutcome::Executed(CheatType::Money)
        }
        ConsoleCommand::AddMana(amount) => {
            execute_cheat_amount(world, kwd, CheatType::Mana, amount);
            CheatOutcome::Executed(CheatType::Mana)
        }
        ConsoleCommand::SpawnImps { level, amount } => {
            if amount < MIN_SPAWN_AMOUNT {
                return CheatOutcome::Error(ConsoleError::AmountTooSmall);
            }
            let Some(imp_id) = kwd.imp_id else {
                return CheatOutcome::Error(ConsoleError::UnknownCreature("Imp".to_string()));
            };
            spawn_creatures(world, kwd, imp_id, level, amount);
            CheatOutcome::SpawnedCreature {
                creature_id: imp_id,
                level,
                amount,
            }
        }
        ConsoleCommand::SpawnCreature { name, level, amount } => {
            if amount < MIN_SPAWN_AMOUNT {
                return CheatOutcome::Error(ConsoleError::AmountTooSmall);
            }
            let Some(creature_id) = find_creature(kwd, &name) else {
                return CheatOutcome::Error(ConsoleError::UnknownCreature(name));
            };
            spawn_creatures(world, kwd, creature_id, level, amount);
            CheatOutcome::SpawnedCreature {
                creature_id,
                level,
                amount,
            }
        }
    }
}

/// Существо каталога по имени без учёта регистра (`GameConsole.findCreature`).
pub fn find_creature(kwd: &KwdFile, name: &str) -> Option<i16> {
    let name = name.to_lowercase();
    kwd.creatures
        .as_ref()?
        .iter()
        .find(|(_, creature)| creature.name.to_lowercase() == name)
        .map(|(&id, _)| id)
}

fn spawn_creatures(world: &mut World, kwd: &KwdFile, creature_id: i16, level: i32, amount: i32) {
    let Some(center) = world
        .keeper(LOCAL_PLAYER)
        .and_then(|keeper| keeper.dungeon_heart_location())
    else {
        return;
    };
    let level = level.clamp(0, i32::from(u8::MAX)) as u8;
    for _ in 0..amount {
        world.spawn_creature(
            kwd,
            creature_id,
            LOCAL_PLAYER,
            [center.0 as f32 + 0.5, center.1 as f32 + 0.5],
            level,
            SpawnKind::Place,
        );
    }
}

/// `CheatController.onCheat` для читов, которые уже есть в мире.
pub fn execute_cheat(world: &mut World, kwd: &KwdFile, cheat: CheatType) {
    let amount = match cheat {
        CheatType::Money => CHEAT_MONEY_AMOUNT,
        CheatType::Mana => CHEAT_MANA_AMOUNT,
        _ => 0,
    };
    execute_cheat_amount(world, kwd, cheat, amount);
}

/// Как [`execute_cheat`], но читы `MONEY`/`MANA` берут заданную сумму
/// (у фраз читов она фиксированная, у команд консоли — из аргумента).
pub fn execute_cheat_amount(world: &mut World, kwd: &KwdFile, cheat: CheatType, amount: i32) {
    match cheat {
        CheatType::Money => {
            world.add_gold(kwd, LOCAL_PLAYER, None, amount);
        }
        CheatType::Mana => {
            world.add_keeper_mana(LOCAL_PLAYER, amount);
        }
        CheatType::LevelMax => {
            let ids: Vec<WorldCreatureId> = world
                .creatures()
                .filter(|(_, creature)| creature.owner_id == LOCAL_PLAYER)
                .map(|(id, _)| id)
                .collect();
            for id in ids {
                world.level_up_creature(kwd, id, MAX_CREATURE_LEVEL, 0);
            }
        }
        CheatType::PayDay => world.pay_day_now(LOCAL_PLAYER),
        CheatType::RemoveFow => world.disable_fog_of_war(),
        CheatType::ResetFow => world.reset_fog_of_war(kwd),
        CheatType::WinLevel => {
            if let Some(keeper) = world.keeper_mut(LOCAL_PLAYER) {
                keeper.claim_result_with(true);
            }
        }
        CheatType::UnlockRooms => {
            for (&id, room) in kwd.rooms.iter().flatten() {
                if room.flags & room_flag::BUILDABLE != 0 {
                    world.unlock_researchable_for_debug(LOCAL_PLAYER, ResearchableType::Room, id);
                }
            }
        }
        CheatType::UnlockDoorsTraps => {
            for (&id, _) in kwd.doors.iter().flatten() {
                world.unlock_researchable_for_debug(LOCAL_PLAYER, ResearchableType::Door, id);
            }
            for (&id, _) in kwd.traps.iter().flatten() {
                world.unlock_researchable_for_debug(LOCAL_PLAYER, ResearchableType::Trap, id);
            }
        }
        CheatType::UnlockSpells => {
            for (&id, _) in kwd.keeper_spells.iter().flatten() {
                world.unlock_researchable_for_debug(LOCAL_PLAYER, ResearchableType::Spell, id);
            }
        }
        // `LOOSE_LEVEL`: поражение игрока (`endGame(playerId, false)`).
        CheatType::LooseLevel => {
            if let Some(keeper) = world.keeper_mut(LOCAL_PLAYER) {
                keeper.claim_result_with(false);
            }
        }
        CheatType::Jackpot => {
            if !world.force_casino_jackpot(kwd, LOCAL_PLAYER) {
                log::info!("No gambler of player {LOCAL_PLAYER} could hit the jackpot");
            }
        }
    }
}

/// Локальный игрок окна (`scene::LOCAL_PLAYER` = KEEPER1).
const LOCAL_PLAYER: u8 = KEEPER1_ID as u8;
/// `CheatController.CHEAT_MANA_AMOUNT`/`CHEAT_MONEY_AMOUNT`.
pub const CHEAT_MANA_AMOUNT: i32 = 100_000;
pub const CHEAT_MONEY_AMOUNT: i32 = 100_000;
/// `Utils.MAX_CREATURE_LEVEL`.
const MAX_CREATURE_LEVEL: i32 = 10;

#[cfg(test)]
mod tests {
    use super::*;

    /// Фраза распознаётся целиком, префикс держит набор открытым.
    #[test]
    fn typing_recognizes_cheats_and_prefixes() {
        assert!(CheatType::is_prefix("show me"));
        assert!(!CheatType::is_prefix("show me the mana"));
        assert_eq!(CheatType::from_message("show me the money"), Some(CheatType::Money));

        let mut typing = CheatTyping::default();
        let mut found = None;
        for c in "show me the money".chars() {
            if let Some(cheat) = typing.press(c) {
                found = Some(cheat);
            }
        }
        assert_eq!(found, Some(CheatType::Money));
        assert_eq!(typing.entered(), "");

        // Неверная строка сбрасывает набор.
        for c in "nonsense".chars() {
            typing.press(c);
        }
        assert_eq!(typing.entered(), "");
    }

    /// Команды консоли разбираются с параметрами и ошибками формы.
    #[test]
    fn console_lines_parse() {
        assert_eq!(
            parse_console_command(&parse_console_line("add_gold 250")),
            Ok(ConsoleCommand::AddGold(250))
        );
        assert_eq!(
            parse_console_command(&parse_console_line("add_gold")),
            Err(ConsoleError::NeedsParameter)
        );
        assert_eq!(
            parse_console_command(&parse_console_line("add_gold x")),
            Err(ConsoleError::NotANumber)
        );
        assert_eq!(
            parse_console_command(&parse_console_line("spawn_creature vampire 3 2")),
            Ok(ConsoleCommand::SpawnCreature {
                name: "vampire".to_string(),
                level: 3,
                amount: 2,
            })
        );
        assert_eq!(
            parse_console_command(&parse_console_line("spawn_imps")),
            Ok(ConsoleCommand::SpawnImps { level: 1, amount: 1 })
        );
        assert_eq!(
            parse_console_command(&parse_console_line("unknown")),
            Err(ConsoleError::NotSupported)
        );
    }

    #[test]
    fn first_console_open_shows_help_once_and_tab_completes_registered_prefixes() {
        use ok_assets::kwd::creatures::Creature;
        let mut state = ConsoleState::default();
        let kwd = KwdFile {
            creatures: Some([
                (2, Creature { name: "Black Knight".to_owned(), ..Default::default() }),
                (3, Creature { name: "Black Wizard".to_owned(), ..Default::default() }),
            ].into_iter().collect()),
            ..Default::default()
        };
        assert!(state.toggle());
        assert_eq!(state.output(), &[help_text()]);
        assert!(!state.toggle());
        assert!(state.toggle());
        assert_eq!(state.output(), &[help_text()]);
        for c in "spawn_c".chars() { state.push_char(c); }
        state.complete(&kwd);
        assert_eq!(state.input(), "spawn_creature black_");
        state.push_char('k');
        state.complete(&kwd);
        assert_eq!(state.input(), "spawn_creature black_knight ");
        state.push_char('3');
        state.complete(&kwd);
        assert_eq!(state.input(), "spawn_creature black_knight 3");
        assert!(matches!(parse_console_command(&parse_console_line(state.input())),
            Ok(ConsoleCommand::SpawnCreature { name, level: 3, amount: 1 }) if name == "black knight"));
        state.toggle();
        state.toggle();
        for c in "unlock_".chars() { state.push_char(c); }
        state.complete(&kwd);
        assert!(state.output().iter().any(|line| line == "unlock_spells"));
    }

    /// Ошибки печатаются теми же строками, что в Java.
    #[test]
    fn console_error_messages_match_java() {
        assert_eq!(ConsoleError::NotSupported.message(), "Not supported");
        assert_eq!(
            ConsoleError::NeedsParameter.message(),
            "This command needs at least one parameter"
        );
        assert_eq!(
            ConsoleError::UnknownCreature("Foo".to_string()).message(),
            "Creature Foo doesn't exist"
        );
        assert_eq!(ConsoleError::AmountTooSmall.message(), "Amount must be at least 1!");
    }
}

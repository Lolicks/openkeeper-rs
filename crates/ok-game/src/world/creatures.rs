//! Начальное состояние расставленных существ и управление движением.

use ok_assets::kwd::catalog::TileConstruction;
use ok_assets::kwd::creatures::{animation_type, creature_flag, AttractionType, Creature};
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::things::{
    objective, thing_creature_flag, thing_creature_flag2, CreatureThing, GoodCreature, Thing,
};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::pay::misc_value;
use super::research_work::AiState;
use super::{
    CreatureTaskKind, DigWork, GameEvent, GameEventType, ResearchWork, TaskTooltip, World,
    WorldDoorId, FLOOR_HEIGHT, NEUTRAL_PLAYER_ID,
};
use crate::keeper::{GOOD_PLAYER_ID, KEEPER1_ID};
use crate::movement::{
    distance_squared, max_speed, position_tile, push_back_from_blocking_door, Ground, Health,
    PathRetry, PlanePoint, Pose, Route, RoutePlan, RouteRequest, Steering,
};
use crate::navigation::{Navigable, NavigationAgent, PathFinder, Point};

// N1: `world/possessed.rs` объявлен здесь, потому что `world.rs` принадлежит
// другому агенту. При переносе объявления в `world.rs` удалить `#[path]` и
// `mod possessed;` отсюда, оставив `pub use possessed::{PossessedMovement, TILE_WIDTH};`.
#[path = "possessed.rs"]
mod possessed;
pub use possessed::{PossessedMovement, TILE_WIDTH};

// Аналогично `possessed` выше: `world/creature_spells.rs` объявлен здесь,
// потому что `world.rs` принадлежит другому агенту. При переносе
// объявления в `world.rs` удалить `#[path]` и `mod creature_spells;`
// отсюда (в файле пути `super::super::` станут `super::`).
#[path = "creature_spells.rs"]
mod creature_spells;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorldCreatureId(pub(super) usize);

/// `Utils.BLOOD_TYPES` оригинала.
pub const BLOOD_TYPES: [&str; 7] = ["IkI", "BO", "PoE", "BA", "MoO", "O", "ARh"];

/// `Utils.CREATURE_NAMES` оригинала (порядок важен: выбор по индексу).
pub const CREATURE_NAMES: [&str; 499] = [
    "Telos",
    "Murmyr",
    "Petripher",
    "Thanos",
    "Poge",
    "Drotte",
    "Ghast",
    "Snitch",
    "Samsar",
    "Botulic",
    "Agaric",
    "Mordechai",
    "Aorta",
    "Slay",
    "Carotida",
    "Flint",
    "Madloc",
    "Saad",
    "Gristle",
    "Callus",
    "Ako",
    "Kraken",
    "Stendhal",
    "Phung",
    "Scurvide",
    "Caries",
    "Carnivos",
    "Schismus",
    "Baphet",
    "Lector",
    "Prole",
    "Cataractus",
    "Chthon",
    "Pawnch",
    "Kragen",
    "Ithaque",
    "Polidori",
    "Cyclop",
    "Gregor",
    "Monculus",
    "Fugue",
    "Penumbra",
    "Rorty",
    "Phlebol",
    "Bhutt",
    "Tussoc",
    "Umbra",
    "Jugula",
    "Prowl",
    "Gigos",
    "Philtre",
    "Magister",
    "Thanatar",
    "Animus",
    "Shelag",
    "Deodand",
    "Armandaz",
    "Shadrach",
    "Nefarius",
    "Hurse",
    "Goad",
    "Medael",
    "Masoch",
    "Ozymandias",
    "Frood",
    "Tungue",
    "Abrax",
    "Pestilus",
    "Cromlech",
    "Cacus",
    "Lazuli",
    "Letharge",
    "Furor",
    "Pallor",
    "Crom",
    "Tenticol",
    "Gnatspur",
    "Turnspit",
    "Skullsunder",
    "Grelchfork",
    "Flybore",
    "Meatnik",
    "Stingpin",
    "Ratsack",
    "Catlash",
    "Ratfretter",
    "Haglash",
    "Flymeat",
    "Myrkin",
    "Gougewheal",
    "Gallscrape",
    "Wormish",
    "Uddergripe",
    "Flynchknot",
    "Stonegore",
    "Wyrmcast",
    "Molespit",
    "Cacodemus",
    "Nicodemus",
    "Grume",
    "Cruor",
    "Ichor",
    "Sorrow",
    "Strafe",
    "Jubal",
    "Gnoll",
    "Cruach",
    "Keppel",
    "Sequestor",
    "Toxicor",
    "Nadrattle",
    "Fordor",
    "Gnaw",
    "Pynch",
    "Maelstrom",
    "Rage",
    "Khir",
    "Uhlan",
    "Whumpus",
    "Rumpus",
    "Scrum",
    "Bez",
    "Saltus",
    "Funes",
    "Perfidius",
    "Pulchre",
    "Barrow",
    "Spay",
    "Khanal",
    "Slugg",
    "Braze",
    "Nebulus",
    "Autarc",
    "Odir",
    "Shroud",
    "Lictor",
    "Fleck",
    "Sorku",
    "Pyre",
    "Dolmen",
    "Zelus",
    "Turjan",
    "Fervor",
    "Acanthus",
    "Avernus",
    "Ultan",
    "Pecksniff",
    "Cant",
    "Palter",
    "Bert",
    "Carnek",
    "Mantus",
    "Swill",
    "Drow",
    "Bospha",
    "Kevin",
    "Sloph",
    "Vulgor",
    "Rankle",
    "Bonemeal",
    "Leon",
    "Marune",
    "Geddon",
    "Veigle",
    "Corax",
    "Locus",
    "Caliban",
    "Krite",
    "Miro",
    "Micturus",
    "Vurne",
    "Typhon",
    "Coleric",
    "Kronos",
    "Mesmyr",
    "Thabala",
    "Corvus",
    "Tartarus",
    "Glyph",
    "Zoa",
    "Brudegrim",
    "Mignon",
    "Sephir",
    "Arkum",
    "Melchior",
    "Gurloes",
    "Balphegor",
    "Belloc",
    "Grimoire",
    "Ultare",
    "Squatch",
    "Dourif",
    "Garlech",
    "Hermann",
    "Cloot",
    "Glaucus",
    "Garm",
    "Phleg",
    "Gorgo",
    "Belisar",
    "Sulcus",
    "Valdegrin",
    "Tyram",
    "Spawn",
    "Myrmid",
    "Sapir",
    "Whorl",
    "Spoor",
    "Clave",
    "Nubble",
    "Stego",
    "Vlek",
    "Gatcheman",
    "Shintaro",
    "Kreep",
    "Gorge",
    "Dorfen",
    "Phegg",
    "Gizzard",
    "Quell",
    "Thwart",
    "Flog",
    "Mote",
    "Flay",
    "Quiver",
    "Curdel",
    "Gangren",
    "Saleph",
    "Gudgeon",
    "Primus",
    "Blain",
    "Eblis",
    "Grule",
    "Chaldis",
    "Grailbait",
    "Cardolan",
    "Nidus",
    "Sputum",
    "Scutum",
    "Phage",
    "Prestiger",
    "Khalech",
    "Scrote",
    "Hellot",
    "Thrall",
    "Grote",
    "Bob",
    "Maff",
    "Orghul",
    "Hakim",
    "Tritoch",
    "Ominus",
    "Mopik",
    "Bogus",
    "Obol",
    "Magog",
    "Malrubius",
    "Cheop",
    "Torc",
    "Jorg",
    "Clench",
    "Vilish",
    "Phog",
    "Azrael",
    "Gort",
    "Gorse",
    "Boderik",
    "Roach",
    "Hellion",
    "Shadrac",
    "Leech",
    "Glock",
    "Bubo",
    "Pumice",
    "Droog",
    "Gibbus",
    "Scullion",
    "Nute",
    "Sturge",
    "Throtter",
    "Orphyr",
    "Goitre",
    "Coops",
    "Dirge",
    "Alizarin",
    "Madderose",
    "Ghule",
    "Vulpus",
    "Lupus",
    "Morg",
    "Ossifer",
    "Kade",
    "Swelter",
    "Carmine",
    "Fuskus",
    "Vespertine",
    "Udo",
    "Vlad",
    "Gorkimir",
    "Phistuler",
    "Mephit",
    "Cotter",
    "Thorgen",
    "Goloch",
    "Pulsipher",
    "Azarin",
    "Nenuphar",
    "Wrake",
    "Kord",
    "Yaphet",
    "Jael",
    "Noctivagant",
    "Caligin",
    "Tumulus",
    "Spume",
    "Niph",
    "Vermilion",
    "Kardec",
    "Alzabo",
    "Pelerin",
    "Vegan",
    "Naga",
    "Skuld",
    "Mutager",
    "Talos",
    "Fidus",
    "Vulcan",
    "Gantor",
    "Nimrod",
    "Megistus",
    "Ermite",
    "Rumen",
    "Swellpit",
    "Crank",
    "Molder",
    "Munch",
    "Rench",
    "Thule",
    "Fagor",
    "Vogus",
    "Ochre",
    "Prolix",
    "Botch",
    "Noctur",
    "Megalo",
    "Quirkus",
    "Bron",
    "Sulis",
    "Bede",
    "Mike",
    "Mawl",
    "Grombold",
    "Klammer",
    "Mantric",
    "Smeeg",
    "Quebus",
    "Corlac",
    "Mane",
    "Purge",
    "Fengor",
    "Scrofule",
    "Trego",
    "Krabbs",
    "Rickets",
    "DeGrue",
    "Verdemis",
    "Nenuphrin",
    "Palaemon",
    "Ankus",
    "Mordicant",
    "Phirus",
    "Boremite",
    "Fuligin",
    "Weevil",
    "Syrinx",
    "Vidor",
    "Moraine",
    "Quagmire",
    "Tallow",
    "Dragan",
    "Blyte",
    "DeGrise",
    "Malefric",
    "Scrawn",
    "Fust",
    "Putre",
    "Mudlust",
    "Snipe",
    "Drudge",
    "Tartaric",
    "Oolon",
    "Grinder",
    "Sapper",
    "Mithras",
    "Magmas",
    "Ferral",
    "Cloy",
    "Andante",
    "Myrk",
    "Tycho",
    "Bludgeon",
    "Lardsac",
    "Nodos",
    "Edema",
    "Polyp",
    "Lothar",
    "Kurt",
    "Whelt",
    "Croak",
    "Rasmus",
    "Mirk",
    "Oriander",
    "Urmeric",
    "Pock",
    "Furis",
    "Cerebus",
    "Ikari",
    "Cranioch",
    "Julian",
    "Tolchok",
    "Shade",
    "Skimpy",
    "Pinion",
    "Merle",
    "Occator",
    "Notch",
    "Wort",
    "Molok",
    "Thoog",
    "Kane",
    "Quilk",
    "Gibbet",
    "Rancor",
    "Verrucus",
    "Boon",
    "Susan",
    "Caro",
    "Dave",
    "Dural",
    "Pogrom",
    "Mungo",
    "Osric",
    "Igor",
    "Brand",
    "Orcus",
    "Gill",
    "Fengus",
    "Bugpus",
    "Casca",
    "Pugh",
    "Gaspar",
    "Ingro",
    "Scabmeat",
    "Flaire",
    "Vellum",
    "Nihil",
    "Bolus",
    "Fickel",
    "Berk",
    "Torus",
    "Osmo",
    "Kasper",
    "Beedle",
    "Mook",
    "Spudd",
    "Caleb",
    "Seath",
    "Brian",
    "Boris",
    "Ralpartha",
    "Bel",
    "Kludo",
    "Mantissa",
    "Sotto",
    "Ludo",
    "Mysticor",
    "Priap",
    "Whipp",
    "Grelch",
    "Mulch",
    "Mucor",
    "Loam",
    "Prang",
    "Bane",
    "Odo",
    "Smirch",
    "Orzac",
    "Tome",
    "Phestre",
    "Scurge",
    "Rictus",
    "Hatchett",
    "Gewgog",
    "Slake",
    "Ratchett",
    "Threck",
    "Galen",
    "Mortis",
    "Delver",
];

/// Java Utils.generateCreatureName/Utils.generateBloodType share Utils.RANDOM
/// with the systems that call Utils.getRandomItem and Utils.getRandomInteger.
fn creature_identity(rng: &mut crate::navigation::JavaRandom) -> (String, String) {
    let name = CREATURE_NAMES[rng.next_int(CREATURE_NAMES.len() as u32) as usize];
    let blood = BLOOD_TYPES[rng.next_int(BLOOD_TYPES.len() as u32) as usize];
    (name.to_string(), blood.to_string())
}

/// Порт `CreatureFall.FallType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallType {
    /// Сброшено из руки, приземляется оглушённым (`DROPPED`).
    Dropped,
    /// Вызвано, приземляется стоя (`CONJURED`). Вызов пока не перенесён.
    #[allow(dead_code)]
    Conjured,
    /// Сброшено в середину портала, проваливается и уходит из подземелья.
    PortalDrop,
}

/// Порт компонента `CreatureFall` вместе с вертикальной координатой
/// `Position.position.y`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreatureFall {
    pub fall_type: FallType,
    /// Текущая высота `Position.position.y`.
    pub height: f32,
}

/// Порт `ICreaturesController.SpawnType` (порядок Java): чем существо
/// появляется в мире (`CreaturesController.setCreatureStateAndPosition`,
/// :446-469). Только `ENTRANCE` входит в подземелье (`ENTERING_DUNGEON`
/// до сдвига на `PORTAL_ENTRANCE`); `CONJURE` падает вызванным без
/// автомата; `PLACE` и `DROP` в порту спавна автомата не получают
/// (`PLACE` — `IDLE` со следующего такта, `DROP` — состоянием по месту,
/// которое здесь пока не используется: его несут сброс рукой и метка
/// `ACT_AS_DROPPED` партии героев).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnKind {
    /// `PLACE`: существо поставлено на место.
    Place,
    /// `DROP`: «брошено» (редактор/тюрьма/пыточная) — для будущего
    /// использования спавном, сейчас вызовов с ним нет.
    Drop,
    /// `ENTRANCE`: вход через портал в подземелье.
    Entrance,
    /// `CONJURE`: вызвано (бесы спецпредмета, `CreateCreature`, Жнец).
    Conjure,
}

/// `CreaturesController.HERO_LAIR_TERRAIN_ID`: земля Логова героев, на
/// которую возвращается герой-`tool` из Hero Toolbox.
pub(super) const HERO_LAIR_TERRAIN_ID: u8 = 35;

/// Порт `PlayerObjective.ObjectiveType.KILL` (`MAKE_OBJECTIVE`, targetId 1).
#[allow(dead_code)] // Цели `MAKE_OBJECTIVE` создаются задачами героев.
pub const PLAYER_OBJECTIVE_KILL: u8 = 1;
/// Порт `PlayerObjective.ObjectiveType.IMPRISON` (`MAKE_OBJECTIVE`, targetId 2).
#[allow(dead_code)]
pub const PLAYER_OBJECTIVE_IMPRISON: u8 = 2;
/// Порт `PlayerObjective.ObjectiveType.CONVERT` (`MAKE_OBJECTIVE`, targetId 3).
#[allow(dead_code)]
pub const PLAYER_OBJECTIVE_CONVERT: u8 = 3;

/// Порт компонента `Turncoat`: существо до `end_time` сражается на стороне
/// `player_id`, оставаясь собственностью своего хранителя (жалованье,
/// логово, задачи).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turncoat {
    /// Игрок, за сторону которого сражается существо.
    pub player_id: u8,
    /// Игровое время, когда заклинание заканчивается.
    pub end_time: f64,
}

/// `SummonedReaperSystem.UPKEEP_DELAY_SECONDS`: первые 50 секунд Жнец
/// бесплатен.
pub const REAPER_UPKEEP_DELAY_SECONDS: f64 = 50.0;
/// `SummonedReaperSystem.LEAVE_DURATION_SECONDS`: через сколько после начала
/// ухода Жнец исчезает.
pub const REAPER_LEAVE_DURATION_SECONDS: f64 = 6.0;
/// `SummonedReaperSystem.MANA_CHECK_INTERVAL_SECONDS`.
const REAPER_MANA_CHECK_INTERVAL_SECONDS: f64 = 1.0;

/// Порт компонента `Frozen`: существо стоит оглушённым от `start_time`
/// на `duration` игровых секунд (`FreezeSystem`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Frozen {
    pub(super) start_time: f64,
    pub(super) duration: f64,
    pub(super) applied_to_ai: bool,
}

/// Порт компонента `Poisoned`: урон яда каждый такт, пока не вышли тики
/// (`HealthSystem.poison`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Poisoned {
    pub(super) ticks_left: i32,
    pub(super) damage: i32,
}

/// Заклинание в книге существа: порт компонента `CreatureSpell`
/// (`game.component`), сокращённый до id каталога и момента готовности.
/// Дистанция и перезарядка берутся из каталога по id при касте, как
/// `range`/`rechargeTime` runtime-компонента при создании в Java.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CreatureSpellSlot {
    /// `CreatureSpell.creatureSpellId`: ключ каталога
    /// `KwdFile.creature_spells`.
    pub(crate) spell_id: u8,
    /// Момент, когда заклинание снова готово (`start + recharge / 0.8`);
    /// `-inf` у свежего заклинания — готово всегда.
    pub(crate) recharge_until: f64,
}

/// Порт компонента `SummonedReaper`. Создаётся заклинанием вызова Рогатого
/// жнеца; `None` у обычных существ.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SummonedReaper {
    /// `SummonedReaper.summonTime`: когда Жнец появился.
    pub summon_time: f64,
    /// `SummonedReaper.lifetime`: сколько секунд он остаётся; `0` — пока
    /// хранитель платит ману.
    pub lifetime: f64,
    /// `SummonedReaper.manaDrain`: мана в секунду после бесплатных 50 секунд.
    pub mana_drain: i32,
    /// `SummonedReaper.manaCheckTime`: время последней проверки оплаты,
    /// `None` — `NOT_YET`, хранитель ещё не платит.
    pub mana_check_time: Option<f64>,
    /// `SummonedReaper.leaveTime`: когда Жнец начал уходить, `None` —
    /// `NOT_YET`.
    pub leave_time: Option<f64>,
}

impl SummonedReaper {
    pub fn new(summon_time: f64, lifetime: f64, mana_drain: i32) -> Self {
        Self {
            summon_time,
            lifetime,
            mana_drain,
            mana_check_time: None,
            leave_time: None,
        }
    }

    /// `SummonedReaper.isLeaving`.
    pub fn is_leaving(&self) -> bool {
        self.leave_time.is_some()
    }

    /// `SummonedReaper.isPaying`.
    pub fn is_paying(&self) -> bool {
        self.mana_check_time.is_some()
    }
}

/// `CreatureFallSystem.GRAVITY`.
const FALL_GRAVITY: f32 = 2.0;
/// `WorldUtils.DROP_HEIGHT`: `FLOOR_HEIGHT + 0.5 * TILE_HEIGHT` (тайл = 1).
pub(super) const DROP_HEIGHT: f32 = FLOOR_HEIGHT + 0.5;

/// Особый эффект сброса существа на тайл комнаты
/// (`GameWorldController.dropCreature`, Java 1388-1545).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropRoomEffect {
    /// Обычная земля или комната без особых правил.
    None,
    /// Бассейн Храма: существо приносится в жертву. `SacrificeController`
    /// не портирован, поэтому сброс отклоняется (TODO в вызове).
    Sacrifice,
    /// Prison or free torture device: a captive does not fall.
    Prisoner { control_id: u8 },
    Torture { room: u32, device: super::WorldObjectId },
    /// Центр своего Портала: существо уходит из подземелья
    /// (`CreatureFall(PORTAL_DROP)`).
    Portal,
    /// Яма Арены: `CombatPitFighter`, контроль переходит хранителю Арены.
    PitFighter { control_id: u8, room: u32 },
    /// Своя тюрьма: пленник освобождается и сбрасывается обычным падением.
    ReleasePrisoner,
}

/// Stable identity retained until a spell leaves the caster.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CreatureCastTarget {
    Creature(WorldCreatureId),
    Trap(usize),
}

/// Только состояние при загрузке; не FSM `CreatureAi`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatureCondition {
    Mobile,
    Unconscious,
    Dead,
}

#[derive(Debug)]
pub struct WorldCreature {
    /// `CreatureComponent.creatureId` (`short` в Java).
    pub creature_id: i16,
    /// `CreatureComponent.name` (`Utils.generateCreatureName`).
    pub(super) name: String,
    /// `CreatureComponent.bloodType` (`Utils.generateBloodType`).
    pub(super) blood_type: String,
    pub owner_id: u8,
    /// `Owner.controlId`: хранитель, управляющий существом. У свободного
    /// существа совпадает с `owner_id`, у пленника — держатель.
    pub(super) control_id: u8,
    /// `CreatureImprisoned`: существо в тюрьме чужого хранителя.
    pub(super) imprisoned: bool,
    /// `CreatureTortured` в упрощённом виде: устройства пыток
    /// (`RoomTortureeControl`) не портированы, поэтому хранится только статус.
    pub(super) tortured: bool,
    /// `Interaction.slappable` (`CreatureFlag.CAN_BE_SLAPPED`).
    pub(super) can_be_slapped: bool,
    /// `CreatureFlag.IS_IMMUNE_TO_TURNCOAT`.
    pub(super) immune_to_turncoat: bool,
    /// Компонент `Turncoat`, если заклинание ещё действует.
    pub(super) turncoat: Option<Turncoat>,
    /// Компонент `Frozen`, пока существо заморожено.
    pub(super) frozen: Option<Frozen>,
    /// Компонент `Poisoned`, пока яд действует.
    pub(super) poisoned: Option<Poisoned>,
    /// `Armour.endTime`, пока броня действует.
    pub(super) armour: Option<f64>,
    /// `Invulnerable.endTime`, пока неуязвимость действует.
    pub(super) invulnerable: Option<f64>,
    /// `Invisible.endTime`, пока невидимость действует.
    pub(super) invisible: Option<f64>,
    /// `OnFire.endTime`, пока существо горит (эффекты пламени — U34).
    pub(super) on_fire: Option<f64>,
    /// Момент конца состояния `CHICKEN` (`CreatureAi.duration`).
    pub(super) chicken_end: Option<f64>,
    /// Компонент `SummonedReaper`, если существо вызвано заклинанием.
    pub(super) summoned_reaper: Option<SummonedReaper>,
    /// Компонент `PortalAttracted`: существо пришло через портал и считается
    /// в лимите порталов (`CreatureSpawnSystem`).
    pub(super) portal_attracted: bool,
    pub level: u8,
    /// `CreatureComponent.height` с поправкой на уровень.
    pub height: f32,
    /// `CreatureExperience.experience`.
    pub experience: i32,
    /// `CreatureExperience.experienceToNextLevel`.
    pub experience_to_next_level: i32,
    /// `CreatureExperience.experiencePerSecond`.
    pub experience_per_second: i32,
    /// `CreatureExperience.experiencePerTickTraining`.
    pub experience_per_tick_training: i32,
    /// `timeWorkingByEntityId`: `None` до первого такта работы.
    pub(super) experience_work_time: Option<f64>,
    /// `TaskComponent.taskType == TRAIN`: потеря опыта отключена и на пути к тренировке.
    pub(super) training_task: bool,
    /// `TaskComponent.taskStarted`: существо уже входит в обучаемый набор.
    pub(super) training_started: bool,
    /// `CombatPitFighter` (Арена ещё не перенесена).
    pub(super) combat_pit_room: Option<u32>,
    pub trigger_id: Option<u16>,
    pub condition: CreatureCondition,
    /// `Death.startTime`: с этого времени `DeathSystem` отсчитывает распад.
    /// Загруженный `Thing.DeadBody` стартует с 0; убитое существо — со
    /// времени смерти (`HealthSystem.processDeath`).
    pub(super) dead_body_since: Option<f64>,
    /// `DeathSystem` удалил сущность: слот остаётся, но существа больше нет.
    pub(super) removed: bool,
    pub health: Option<Health>,
    pub gold: i32,
    pub max_gold: i32,
    pub efficiency: i32,
    /// Существо удерживается рукой хранителя и временно не отображается в мире.
    pub(super) hand_carried: bool,
    /// `Slapped.startTime`; таймер шлепка и бонуса к работе.
    pub(super) slap_started_at: Option<f64>,
    /// Бонус +10 к эффективности уже начислен.
    pub(super) slap_work_bonus: bool,
    /// `SpeedChange.endTime`: ускорение от шлепка действует до этого времени.
    pub(super) slap_speed_until: Option<f64>,
    /// `CreatureAttributes.slapDamage`.
    pub(super) slap_damage: i32,
    /// `CreatureAttributes.angerSlap`, разовый гнев без деления на такты.
    pub(super) anger_slap: i32,
    /// `CreatureAttributes.timeSleep` в секундах.
    pub(super) time_sleep: u32,
    pub worker: bool,
    /// `Creature.CreatureFlag.CAN_BE_PICKED_UP` (`Interaction.pickUppable`).
    can_be_picked_up: bool,
    pub peaceful: bool,
    pub research_per_tick: i32,
    /// `CreatureComponent.manaGenPrayer`.
    pub mana_gen_prayer: i32,
    /// `Mana.manaGeneration` (`CreaturesController.createCreature`): у беса
    /// `MANA_GENERATION_IMP`, у вызванного Жнеца — цена содержания.
    pub mana_generation: i32,
    /// `FollowTarget` на знамя Призыва к оружию.
    pub(super) call_to_arms: Option<super::WorldBannerId>,
    /// `FollowTarget` на лидера партии (`FOLLOW`): ведомое существо
    /// держится рядом с ним.
    pub(super) follow_target: Option<WorldCreatureId>,
    /// `CreatureComponent.manufacturePerTick`.
    pub manufacture_per_tick: i32,
    /// `CreatureComponent.decomposeValue`.
    pub decompose_value: i32,
    /// `CreatureComponent.tortureTimeToConvert`.
    pub torture_time_to_convert: f32,
    /// `CreatureComponent.posessionManaCost`.
    pub possession_mana_cost: i32,
    /// `Party` component: партия существа; `None` — вне партии.
    pub party_id: Option<u32>,
    /// `PartyController.isPartyLeader(this)`: ведомый дверь не ломает (N14).
    pub is_leader: bool,
    /// `Thing.HeroParty.id` геройской партии существа (в KWD допустим и id 0).
    /// Отдельно от `party_id` (`Party`-компонент Java): здесь id вещи
    /// партии из KWD, по нему `PARTY_*`-условия и спавн партии находят
    /// своих существ. Поля — `pub`, как соседние `party_id`/`is_leader`:
    /// `triggers_logic` живёт в корне крейта и читает их напрямую.
    pub hero_party_id: i32,
    /// Индекс члена в `hero_party_members` вещи партии (порядок вставки
    /// `SequencedMap`, `PartyController.java:48,57-60`): им определяется
    /// порядок преемственности лидера. `0` у существ не из вещи партии.
    pub(super) hero_party_member_index: u8,
    /// Флаг `FOLLOWER` вещи члена партии: без него существо не наследует
    /// лидерство (`PartyController.java:163`), как бы близко ни стоял.
    pub(super) hero_follower: bool,
    /// `Thing.HeroParty.Objective` существа (сырое значение; `0` — `NONE`).
    pub hero_objective_kind: u8,
    /// Цель задачи героя: id action point для `SEND_TO_ACTION_POINT`,
    /// иначе id игрока-цели (`KILL_PLAYER`/`KILL_CREATURES`/`STEAL_GOLD`).
    /// В Java `Objective` хранит обе цели; `TaskManager` читает по виду
    /// задачи ровно одну, её и сохраняет это поле при загрузке.
    pub hero_objective_target: i32,
    /// Independently retained action-point target, as in Java Objective.
    pub(crate) hero_objective_action_point_id: i32,
    pub(crate) hero_objective_player_id: u8,
    pub(crate) waypoint_destination: Option<(u8, Point)>,
    /// Следующий шаг WORK: смена точки либо движение к выбранному пятну.
    pub(crate) waypoint_step: Option<super::hero_parties::WaypointStep>,
    pub(crate) hero_march: Option<super::hero_parties::HeroMarch>,
    pub(crate) gold_theft: Option<super::hero_parties::HeroGoldTheft>,
    /// Компонент `PlayerObjective` (`CreatureTriggerControl.java:217-230`,
    /// действие `MAKE_OBJECTIVE`): объектив игрока на это существо —
    /// `PLAYER_OBJECTIVE_KILL`/`IMPRISON`/`CONVERT`; `None` — Off (targetId 0).
    /// Сценарный триггер меняет цель; рендер только рисует иконку.
    pub player_objective: Option<u8>,
    /// Компонент `ReturnToHeroLair`: флаг `RETURN_TO_HERO_LAIR` вещи
    /// `GoodCreature` (раненый герой отступает в Логово героев,
    /// `CreatureController.withdrawToHeroLair`).
    pub(super) return_to_hero_lair: bool,
    /// `CreatureComponent.tool`: герой из Hero Toolbox — флаг
    /// `I_AM_A_TOOL` вещи `GoodCreature` (`CreatureFlag2` вещи, не
    /// определения существа; ставится только при загрузке,
    /// `CreaturesController.loadCreatures`).
    pub(super) tool: bool,
    /// `PossessedMovement`: намерение движения вселённого существа (N1).
    pub(super) possessed_movement: Option<PossessedMovement>,
    pub pose: Pose,
    pub(super) base_speed: f32,
    movement: Navigable,
    pub(super) fighter: bool,
    pub(super) navigation: Option<Route>,
    pub(super) retry: Option<PathRetry>,
    steering: Option<Steering>,
    /// `PositionSystem.mapTilesByEntities`: тайл, где руление оставило
    /// существо в прошлом такте; откат из блокирующей двери идёт в его центр.
    pub(super) last_tile: Option<Point>,
    pub(super) research_work: Option<ResearchWork>,
    /// Задача `Train`: тренировка в Тренировочной комнате.
    pub(super) train_work: Option<super::TrainWork>,
    /// Задача `Manufacture`: производство в мастерской.
    pub(super) manufacture_work: Option<super::ManufactureWork>,
    /// Компонент `BattleMember`: битва, в которой сражается существо.
    pub(super) battle_member: Option<super::BattleMember>,
    /// Компонент `HauledBy`: рабочий, который тащит это тело.
    pub(super) hauled_by: Option<WorldCreatureId>,
    /// Компонент `CasinoBigWinner`: крупный выигрыш в Казино.
    pub(super) casino_big_winner: Option<super::CasinoBigWinner>,
    /// Задача `Gamble`: азартная игра в Казино.
    pub(super) gamble_work: Option<super::GambleWork>,
    /// Задача `CollectWinnings`: сбор выигрыша.
    pub(super) collect_work: Option<super::CollectWork>,
    /// Компонент `CreatureTortured`: состояние жертвы пыток.
    pub(super) tortured_info: Option<super::CreatureTorturedInfo>,
    /// `CreatureImprisoned.healthCheckTime` (пер-секундное лечение в тюрьме).
    pub(super) imprisoned_health_check: Option<f64>,
    /// Задача `Torture` палача.
    pub(super) torture_work: Option<super::TortureWork>,
    /// Задача `Pray`: молитва в Храме.
    pub(super) pray_work: Option<super::PrayWork>,
    /// Задача `Guard`: служба в Сторожевой в комнате.
    pub(super) guard_work: Option<super::research_work::GuardWork>,
    /// `KeeperAiDropped`: время создания/приземления для ИИ.
    pub(super) ai_dropped_at: Option<f64>,
    /// Внутреннее для метки приземления ИИ.
    pub(super) ai_was_falling: bool,
    /// `KeeperAiMood`: последнее виденное ИИ настроение (0 — нет записи).
    pub(super) ai_mood_seen: u8,
    /// Брошено рукой в бассейн Храма: жертва исполняется следующим тактом.
    pub(super) pending_sacrifice: bool,
    /// `KeeperAiNoPrisoner`: биты хранителей, не берущих в плен (1<<id).
    pub(super) no_prisoner_mask: u32,
    pub(super) research_job_picked_at: Option<f64>,
    /// Состояние автомата; `None` до `initState`.
    pub(super) ai_state: Option<super::research_work::AiState>,
    /// `CreatureAi`: состояние на конец прошлого такта и время входа в него.
    pub(super) recorded_state: Option<super::research_work::AiState>,
    pub(super) state_started_at: f64,
    /// `CreatureHunger`; есть только у существ с `hungerFill` > 0.
    pub(super) hunger: Option<super::CreatureHunger>,
    /// `CreatureComponent.hungerFill`, с поправкой на уровень.
    pub(super) hunger_fill: i32,
    pub(super) eat_work: Option<super::EatWork>,
    /// `CreatureSleep`; есть только у существ с `timeSleep` > 0.
    pub(super) sleep: Option<super::CreatureSleep>,
    /// Задача `ClaimLair` или `GoToSleep`.
    pub(super) lair_work: Option<super::LairWork>,
    /// `CreatureComponent.pay`: жалованье с поправкой на уровень.
    pub(super) pay: i32,
    /// `CreaturePay`: долг, есть только после дня выплаты.
    pub(super) creature_pay: Option<super::CreaturePay>,
    /// Задача `CollectPay`.
    pub(super) pay_work: Option<super::PayWork>,
    /// `CreatureController.motionless`: сколько секунд существо стоит.
    pub(super) motionless: f32,
    pub(super) dig_work: Option<DigWork>,
    /// Задача перевозки рабочего (`ArmTrapTask`/`FetchCorpseTask` и
    /// их доставки, `HaulingSystem`).
    pub(super) haul_work: Option<super::dig_work::HaulWork>,
    pub(super) worker_motionless: Option<f32>,
    /// `WORK` сохраняется на один такт, если задача сама себя сняла.
    pub(super) worker_lost_task: bool,
    /// `Damage`: урон (или лечение), который применит `HealthSystem`.
    pub(super) damage: Option<i32>,
    /// `CreatureRecuperating`: спит в логове.
    pub(super) recuperating: Option<super::CreatureRecuperating>,
    /// `Regeneration.ownLandHealthIncrease` с поправкой на уровень; компонента нет при 0.
    pub(super) own_land_health_increase: i32,
    /// `CreatureComponent.diesInstantly`.
    pub(super) dies_instantly: bool,
    /// `CreatureMood`: гнев по причинам; у трупа его нет.
    pub(super) mood: Option<super::CreatureMood>,
    /// Задача работы настроения: `Sulk`, `Leave`, `Rebel` или `Explore`.
    pub(super) mood_work: Option<super::MoodWork>,
    /// `CreatureMoodJob`: когда список недовольства и ярости последний раз дал работу.
    pub(super) mood_job: (f64, f64),
    /// `CreatureFall`: существо в воздухе, в `FALLEN` или `GETTING_UP`.
    /// Для `Leave` его выставляет задача (`PORTAL_DROP`); `tick_creature_fall`
    /// снимает флаг после приземления (и оглушения).
    pub(super) falling: bool,
    /// Компонент `CreatureFall`; `None`, когда существо стоит на полу.
    pub(super) fall: Option<CreatureFall>,
    /// Остаток `FALLEN` + `GETTING_UP` после приземления (секунды).
    pub(super) fall_recovery: Option<f32>,
    /// Приземление завершено: следующий такт ИИ обязан войти в `IDLE`
    /// через `changeState` (Java `CreatureFallSystem` меняет состояние
    /// сразу, но в рулении нет ни def, ни rng для `IDLE.enter`).
    pub(super) landed_pending_idle: bool,
    /// Pending GO_TO_SLEEP after a deliberate hand drop in the owner's Lair.
    pub(super) lair_rest_on_landing: bool,
    /// `CreatureComponent.stunDuration` (не масштабируется уровнем).
    pub(super) stun_duration: f32,
    /// `Objective(KILL_PLAYER, игрок)` взбунтовавшегося существа.
    pub(super) kill_player: Option<u8>,
    /// `Senses`; только у существ, созданных со здоровьем.
    pub(super) senses: Option<super::combat::Senses>,
    /// `Threat.threat` с поправкой на уровень.
    pub(super) threat: i32,
    /// `CreatureComponent.fear` с поправкой на уровень.
    pub(super) fear: i32,
    /// `Fearless`: флаг `IS_FEARLESS`.
    pub(super) fearless: bool,
    /// `CreatureComponent.runSpeed`, без поправки.
    pub(super) run_speed: f32,
    pub(super) melee: super::combat::MeleeAttack,
    /// `MeleeHit`: удар, который ещё не достиг цели.
    pub(super) melee_hit: Option<super::combat::MeleeHit>,
    /// `Unconscious.startTime`: начало отсчёта до смерти по часам `HealthSystem`.
    pub(super) unconscious_since: Option<f64>,
    /// `AttackTarget`.
    pub(super) attack_target: Option<WorldCreatureId>,
    /// `AttackTarget` на Сердце Подземелья (`DungeonHeartTarget`): объект
    /// Сердца врага, пока существо его бьёт. Взаимоисключающе с
    /// `attack_target`, как один компонент `AttackTarget` в Java.
    pub(super) heart_attack_target: Option<super::WorldObjectId>,
    /// Дверь, которую существо бьёт ближним ударом (`CreatureController.attackDoor`).
    pub(super) attack_door: Option<WorldDoorId>,
    /// `BackOff`.
    pub(super) back_off: Option<super::combat::BackOff>,
    /// `CreatureSpells`: заклинания, доступные по уровню (`setSpells`).
    pub(super) spellbook: Vec<CreatureSpellSlot>,
    /// `CastShot`: заклинание, которое существо ещё не выпустило, и его цель.
    pub(super) cast_pending: Option<(u8, CreatureCastTarget)>,
}

impl WorldCreature {
    /// A keeper-held creature keeps its last pose for bookkeeping, but its
    /// Java Position component is absent until it is dropped.
    pub(super) fn has_map_position(&self) -> bool {
        !self.removed && !self.hand_carried
    }

    /// The Rust state machine initializes Idle lazily, so an absent
    /// `ai_state` alone does not mean the Java CreatureAi component is absent.
    pub(super) fn has_creature_ai(&self) -> bool {
        self.has_map_position()
            && self.condition != CreatureCondition::Dead
            && self.possessed_movement.is_none()
            && !self.fall.is_some_and(|fall| fall.fall_type == FallType::Conjured)
            && !self.summoned_reaper.is_some_and(|reaper| reaper.is_leaving())
    }

    pub(super) fn expire_creature_ai_effects(&mut self, time: f64) {
        if !self.has_creature_ai() {
            return;
        }
        for effect in [&mut self.armour, &mut self.invulnerable, &mut self.invisible] {
            if effect.is_some_and(|end| end <= time) {
                *effect = None;
            }
        }
    }

    pub fn position(&self) -> [f32; 3] {
        [
            self.pose.position[0],
            self.fall.map_or(FLOOR_HEIGHT, |fall| fall.height),
            self.pose.position[1],
        ]
    }

    pub fn navigation(&self) -> Option<&Route> {
        self.navigation.as_ref()
    }

    pub fn base_speed(&self) -> f32 {
        self.base_speed
    }

    /// `Slapped.startTime` и скорость с учётом `SpeedChange` от шлепка.
    pub fn slap_started_at(&self) -> Option<f64> {
        self.slap_started_at
    }

    pub fn hand_carried(&self) -> bool {
        self.hand_carried
    }

    pub fn slap_work_bonus(&self) -> bool {
        self.slap_work_bonus
    }

    pub fn slap_speed_until(&self) -> Option<f64> {
        self.slap_speed_until
    }

    /// `Owner.controlId`: у свободного существа — владелец, у пленника —
    /// держатель (`SlapRules.canSlapCreature`).
    pub fn control_id(&self) -> u8 {
        self.control_id
    }

    /// Компонент `CreatureImprisoned`.
    pub fn is_imprisoned(&self) -> bool {
        self.imprisoned
    }

    /// Упрощённый компонент `CreatureTortured` (устройства пыток не
    /// портированы, см. `GameWorldController.java:1429-1443`).
    pub fn is_tortured(&self) -> bool {
        self.tortured
    }

    /// `CombatPitFighter`: существо сброшено в яму Арены.
    pub fn is_combat_pit_fighter(&self) -> bool {
        self.combat_pit_room.is_some()
    }

    /// Компонент `ReturnToHeroLair`: герой возвращается в Логово героев
    /// при тяжёлом ранении.
    pub fn return_to_hero_lair(&self) -> bool {
        self.return_to_hero_lair
    }

    /// `CreatureComponent.tool`: герой из Hero Toolbox (`I_AM_A_TOOL`),
    /// которого любой хранитель может поднять и вернуть на Hero Lair
    /// (`EntityPickupValidator.isValidOwner(..., tool)`).
    pub fn is_tool(&self) -> bool {
        self.tool
    }

    /// `Interaction.slappable`.
    pub fn is_slappable(&self) -> bool {
        self.can_be_slapped
    }

    /// Компонент `Turncoat`, пока заклинание не снято.
    pub fn turncoat(&self) -> Option<Turncoat> {
        self.turncoat
    }

    /// Компонент `SummonedReaper`, пока Жнец существует.
    pub fn summoned_reaper(&self) -> Option<SummonedReaper> {
        self.summoned_reaper
    }

    /// `CreatureController.getSideId`: сторона, за которую сражается
    /// существо, — владелец или игрок из `Turncoat`.
    pub fn side_id(&self) -> u8 {
        self.turncoat.map_or(self.owner_id, |turncoat| turncoat.player_id)
    }

    /// `Mobile.maxSpeed` во время `SpeedChange`: +50 % к базовой скорости.
    pub fn effective_speed(&self) -> f32 {
        if self.slap_speed_until.is_some() {
            self.base_speed * super::slap::SPEED_UP_PERCENTAGE / 100.0
        } else {
            self.base_speed
        }
    }

    pub fn research_work(&self) -> Option<&ResearchWork> {
        self.research_work.as_ref()
    }

    /// Задача `Train`, если существо тренируется.
    pub fn train_work(&self) -> Option<&super::TrainWork> {
        self.train_work.as_ref()
    }

    /// Задача `Manufacture`, если существо производит в мастерской.
    pub fn manufacture_work(&self) -> Option<&super::ManufactureWork> {
        self.manufacture_work.as_ref()
    }

    /// Компонент `BattleMember`, если существо в битве.
    pub fn battle_member(&self) -> Option<super::BattleMember> {
        self.battle_member
    }

    /// Компонент `HauledBy`: рабочий, тащащий это тело.
    pub fn hauled_by(&self) -> Option<WorldCreatureId> {
        self.hauled_by
    }

    /// Компонент `CasinoBigWinner`, если существо выиграло джекпот.
    pub fn casino_big_winner(&self) -> Option<super::CasinoBigWinner> {
        self.casino_big_winner
    }

    /// Задача `Gamble`, если существо играет в Казино.
    pub fn gamble_work(&self) -> Option<&super::GambleWork> {
        self.gamble_work.as_ref()
    }

    /// Секунды исполнения задачи `Gamble` у стола (`GambleWork.elapsed`);
    /// поля задачи в `casino.rs` видны только модулю `world`, рендеру
    /// нужно значение для цикла анимаций `CreatureViewSystem`.
    pub fn gamble_elapsed(&self) -> Option<f32> {
        self.gamble_work.map(|work| work.elapsed)
    }

    /// Целые секунды азартной игры (`GambleWork.seconds_gambled`).
    pub fn gamble_seconds(&self) -> Option<i32> {
        self.gamble_work.map(|work| work.seconds_gambled)
    }

    /// Компонент `CreatureTortured`, если существо — жертва пыток.
    pub fn tortured_info(&self) -> Option<&super::CreatureTorturedInfo> {
        self.tortured_info.as_ref()
    }

    /// Задача `Torture`, если существо пытает (или терпит пытку).
    pub fn torture_work(&self) -> Option<&super::TortureWork> {
        self.torture_work.as_ref()
    }

    /// Задача `Pray`, если существо молится в Храме.
    pub fn pray_work(&self) -> Option<&super::PrayWork> {
        self.pray_work.as_ref()
    }

    /// Задача `Guard`, если существо сторожит пост в Сторожевой.
    pub fn guard_work(&self) -> Option<&super::research_work::GuardWork> {
        self.guard_work.as_ref()
    }

    /// `FollowTarget`: лидер партии, за которым ведомое существо идёт
    /// в состоянии `FOLLOW`.
    pub fn follow_target(&self) -> Option<WorldCreatureId> {
        self.follow_target
    }

    /// `TaskComponent.taskStarted` задачи тренировки (опыт тренировки).
    pub fn training_started(&self) -> bool {
        self.training_started
    }

    /// `Party.partyId`: `None` — существо вне партии.
    pub fn party_id(&self) -> Option<u32> {
        self.party_id
    }

    /// `PartyController.isPartyLeader(this)`: ведомый дверь не ломает (N14).
    pub fn is_party_leader(&self) -> bool {
        self.is_leader
    }

    /// `Thing.HeroParty.id` геройской партии (id 0 допустим; принадлежность определяет `party_id`).
    pub fn hero_party_id(&self) -> i32 {
        self.hero_party_id
    }

    /// `Thing.HeroParty.Objective` существа (сырое значение).
    pub fn hero_objective_kind(&self) -> u8 {
        self.hero_objective_kind
    }

    /// Цель задачи героя: id action point или id игрока по виду задачи.
    pub fn hero_objective_target(&self) -> i32 {
        self.hero_objective_target
    }

    /// Script's zero AP means no replacement, not clear the current route.
    pub(crate) fn set_scripted_hero_objective(&mut self, kind: u8, player: u8, point: i32) {
        if (kind != self.hero_objective_kind || player != self.hero_objective_player_id)
            && matches!(self.gold_theft, Some(super::hero_parties::HeroGoldTheft::ToGold { .. }))
        {
            self.gold_theft = None;
        }
        if (kind != self.hero_objective_kind || player != self.hero_objective_player_id) && self.hero_march.take().is_some() {
            self.stop_navigation();
        }
        self.hero_objective_player_id = player;
        let on_route = self.hero_objective_kind == objective::SEND_TO_ACTION_POINT;
        if point != 0 {
            self.hero_objective_action_point_id = point;
        } else if on_route {
            // Negative is the runtime waypoint wait marker, not an AP ID.
            self.hero_objective_action_point_id = self.hero_objective_target.saturating_abs();
            if kind == objective::SEND_TO_ACTION_POINT {
                return;
            }
        }
        self.hero_objective_kind = kind;
        self.waypoint_step = None;
        self.waypoint_destination = None;
        self.hero_objective_target = if kind == objective::SEND_TO_ACTION_POINT {
            self.hero_objective_action_point_id
        } else {
            i32::from(player)
        };
    }

    /// PartyController copies the objective kind and AP, not the old
    /// leader's target player or the state of his active task.
    pub(super) fn inherit_party_objective(&mut self, kind: u8, ap: i32) {
        if self.hero_march.take().is_some() {
            self.stop_navigation();
        }
        self.hero_objective_kind = kind;
        self.hero_objective_action_point_id = ap;
        self.hero_objective_target = if kind == objective::SEND_TO_ACTION_POINT {
            ap
        } else {
            i32::from(self.hero_objective_player_id)
        };
        self.waypoint_step = None;
        self.waypoint_destination = None;
        if matches!(self.gold_theft, Some(super::hero_parties::HeroGoldTheft::ToGold { .. })) {
            self.gold_theft = None;
        }
    }

    /// Компонент `PlayerObjective`: объектив игрока (`MAKE_OBJECTIVE`) —
    /// `PLAYER_OBJECTIVE_KILL`/`IMPRISON`/`CONVERT`, `None` — выключен.
    pub fn player_objective(&self) -> Option<u8> {
        self.player_objective
    }

    /// `PossessedMovement` вселённого существа (N1); `None` — существо не
    /// под управлением хранителя.
    pub fn possessed_movement(&self) -> Option<PossessedMovement> {
        self.possessed_movement
    }

    pub fn eat_work(&self) -> Option<&super::EatWork> {
        self.eat_work.as_ref()
    }

    pub fn hunger(&self) -> Option<&super::CreatureHunger> {
        self.hunger.as_ref()
    }

    pub fn sleep(&self) -> Option<&super::CreatureSleep> {
        self.sleep.as_ref()
    }

    pub fn lair_work(&self) -> Option<&super::LairWork> {
        self.lair_work.as_ref()
    }

    /// Задача работы настроения (`Sulk`, `Leave`, `Rebel`, `Explore`).
    pub fn mood_work(&self) -> Option<&super::MoodWork> {
        self.mood_work.as_ref()
    }

    /// Задача настроения — `Sulk` (`CreatureViewSystem`: сердитая
    /// анимация на каждый возглас при sulk-задаче).
    pub fn is_sulking(&self) -> bool {
        self.mood_work
            .is_some_and(|work| work.task == super::MoodTask::Sulk)
    }

    /// `CreatureAi.stateStartedAt`: игровое время входа в текущее
    /// состояние автомата (рендеру — фаза празднования/пыток).
    pub fn state_started_at(&self) -> f64 {
        self.state_started_at
    }

    /// `CreatureFall`: существо в воздухе (или ещё не встало после падения).
    pub fn is_falling(&self) -> bool {
        self.falling
    }

    /// `CreatureRecuperating`: существо отдыхает в логове.
    pub fn is_recuperating(&self) -> bool {
        self.recuperating.is_some()
    }

    /// `CreatureComponent.name`: имя, выданное при создании.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// `CreatureComponent.bloodType`.
    pub fn blood_type(&self) -> &str {
        &self.blood_type
    }

    /// Подсказка текущей задачи (`TaskComponent.taskType` в
    /// `CreatureTextParser`). `gold` золота тайла цели нужен только копанию.
    pub fn task_tooltip(&self, gold: i32) -> TaskTooltip {
        if self.ai_state != Some(AiState::Work) {
            return TaskTooltip::None;
        }
        match self.current_task_kind() {
            // `TaskComponent` есть, но тип в `getTaskTooltip` без текста.
            CreatureTaskKind::None => TaskTooltip::NoText,
            kind => match super::creature_task_text_id(kind, gold) {
                Some(id) => TaskTooltip::Text(id),
                None => TaskTooltip::NoText,
            },
        }
    }

    /// `TaskComponent.taskType` по назначенной работе.
    pub(crate) fn current_task_kind(&self) -> CreatureTaskKind {
        if self.research_work.is_some() {
            return CreatureTaskKind::Research;
        }
        if self.manufacture_work.is_some() {
            return CreatureTaskKind::Manufacture;
        }
        if self.train_work.is_some() {
            return CreatureTaskKind::Train;
        }
        if self.guard_work.is_some() {
            return CreatureTaskKind::None;
        }
        if self.pray_work.is_some() {
            return CreatureTaskKind::Pray;
        }
        if self.torture_work.is_some() {
            return CreatureTaskKind::None;
        }
        if self.gamble_work.is_some() {
            return CreatureTaskKind::None;
        }
        if self.eat_work.is_some() {
            return CreatureTaskKind::GoToEat;
        }
        if let Some(lair) = self.lair_work {
            return match lair {
                super::LairWork::Claim { .. } => CreatureTaskKind::ClaimLair,
                super::LairWork::Sleep { .. } => CreatureTaskKind::GoToSleep,
            };
        }
        if self.dig_work.is_some() {
            return match self.dig_work.map(|work| work.kind_code()) {
                Some(0) => CreatureTaskKind::DigTile,
                Some(1) => CreatureTaskKind::ClaimTile,
                Some(2) => CreatureTaskKind::ClaimRoom,
                Some(3) => CreatureTaskKind::RepairWall,
                Some(4) => CreatureTaskKind::ClaimWall,
                _ => CreatureTaskKind::None,
            };
        }
        if let Some(haul) = self.haul_work {
            use super::dig_work::{BlueprintRef, HaulPhase, HaulWork};
            return match haul {
                HaulWork::Crate {
                    blueprint, phase, ..
                } => match (blueprint, phase) {
                    (BlueprintRef::Trap(_), HaulPhase::Fetch) => CreatureTaskKind::FetchTrapCrate,
                    (BlueprintRef::Trap(_), HaulPhase::Deliver) => CreatureTaskKind::DeliverTrapCrate,
                    (BlueprintRef::Door(_), HaulPhase::Fetch) => CreatureTaskKind::FetchDoorCrate,
                    (BlueprintRef::Door(_), HaulPhase::Deliver) => CreatureTaskKind::DeliverDoorCrate,
                },
                HaulWork::Corpse { phase, .. } => match phase {
                    HaulPhase::Fetch => CreatureTaskKind::FetchCorpse,
                    HaulPhase::Deliver => CreatureTaskKind::CarryCorpseToGraveyard,
                },
                HaulWork::Capture { .. } => CreatureTaskKind::CaptureEnemyCreature,
                HaulWork::Rescue { .. } => CreatureTaskKind::RescueCreature,
                HaulWork::FetchObject { storage, .. } => match storage {
                    // Предмет уже подобран: несут в хранилище
                    // (`CarryObjectToStorageTask`).
                    Some(_) => CreatureTaskKind::CarryObjectToStorage,
                    None => CreatureTaskKind::FetchObject,
                },
            };
        }
        if let Some(mood) = self.mood_work {
            return match mood.task {
                super::MoodTask::Sulk => CreatureTaskKind::Sulk,
                super::MoodTask::Leave { .. } => CreatureTaskKind::Leave,
                super::MoodTask::Rebel => CreatureTaskKind::Rebel,
                super::MoodTask::KillPlayer { .. } => CreatureTaskKind::KillPlayer,
                super::MoodTask::Explore => CreatureTaskKind::None,
            };
        }
        if self.pay_work.is_some() {
            return CreatureTaskKind::None;
        }
        CreatureTaskKind::None
    }

    /// `CreatureFall(FallType.CONJURED)`: вызванное существо падает
    /// стоя (`IDLE_1` в `CreatureViewSystem`), не кувырком.
    pub fn is_conjured_falling(&self) -> bool {
        self.fall
            .is_some_and(|fall| fall.fall_type == FallType::Conjured)
    }

    /// Остаток восстановления после приземления (`FALLEN` +
    /// `GETTING_UP`, секунды); `None` — восстановления нет.
    pub fn fall_recovery_remaining(&self) -> Option<f32> {
        self.fall_recovery
    }

    /// Игрок, которого взбунтовавшееся существо идёт убить (`KILL_PLAYER`).
    pub fn kill_player(&self) -> Option<u8> {
        self.kill_player
    }

    /// `unassingCurrentTask`/`setAssignedTask`: снять задачу существа, какая бы ни была.
    pub(super) fn clear_tasks(&mut self) {
        if self.hero_objective_kind == objective::SEND_TO_ACTION_POINT {
            // Unassign the task, not the scripted objective, when combat or
            // manual handling interrupts an action-point visit.
            self.hero_objective_target = self.hero_objective_action_point_id;
            self.waypoint_destination = None;
            self.waypoint_step = None;
        }
        self.hero_march = None;
        self.research_work = None;
        self.train_work = None;
        self.manufacture_work = None;
        self.gamble_work = None;
        self.collect_work = None;
        self.torture_work = None;
        self.pray_work = None;
        self.guard_work = None;
        self.eat_work = None;
        self.lair_work = None;
        self.pay_work = None;
        self.mood_work = None;
        self.dig_work = None;
        self.haul_work = None;
        self.training_task = false;
        self.training_started = false;
    }

    /// `CreatureComponent.pay`: жалованье за день выплаты.
    pub fn pay(&self) -> i32 {
        self.pay
    }

    /// Задача `CollectPay`, если существо идёт за жалованьем.
    pub fn pay_work(&self) -> Option<&super::PayWork> {
        self.pay_work.as_ref()
    }

    /// `CreaturePay`: долг существа, `None`, если ему ничего не должны.
    pub fn creature_pay(&self) -> Option<&super::CreaturePay> {
        self.creature_pay.as_ref()
    }

    /// Текущее состояние автомата `CreatureState`, если он уже запущен.
    pub fn ai_state(&self) -> Option<super::AiState> {
        self.ai_state
    }

    pub fn dig_work(&self) -> Option<&DigWork> {
        self.dig_work.as_ref()
    }

    /// Задача перевозки (`ArmTrapTask`/`FetchCorpseTask`), если назначена.
    pub fn haul_work(&self) -> Option<&super::dig_work::HaulWork> {
        self.haul_work.as_ref()
    }

    /// Задача сбора выигрыша казино (`CollectWinningsTask`), если назначена.
    pub fn collect_work(&self) -> Option<&super::CollectWork> {
        self.collect_work.as_ref()
    }

    /// `TaskComponent` есть: у работы есть тип или она из тех, что в порте
    /// не имеют текстового типа (охрана, пытки, азартные игры, жалованье,
    /// разведка настроения).
    pub fn has_task(&self) -> bool {
        self.current_task_kind() != CreatureTaskKind::None
            || self.guard_work.is_some()
            || self.torture_work.is_some()
            || self.gamble_work.is_some()
            || self.pay_work.is_some()
            || self
                .mood_work
                .is_some_and(|mood| mood.task == super::MoodTask::Explore)
    }

    /// `CreatureUIState.matches` для IDLE: автомат `CreatureState` простаивает.
    pub fn is_idle(&self) -> bool {
        self.ai_state == Some(AiState::Idle)
    }

    /// `CreatureUIState.matches` для FIGHT: не простаивает и есть цель атаки.
    pub fn is_fighting(&self) -> bool {
        self.ai_state != Some(AiState::Idle) && self.attack_target.is_some()
    }

    /// `CreatureUIState.matches` для BUSY: не простаивает и не дерётся.
    pub fn is_busy(&self) -> bool {
        self.ai_state != Some(AiState::Idle) && self.attack_target.is_none()
    }

    /// `CreatureUIState.matches` для WORK: занятое существо с задачей.
    pub fn is_working(&self) -> bool {
        self.is_busy() && self.has_task()
    }

    pub(super) fn stopped_or_at_walk_end(&self) -> bool {
        self.navigation.as_ref().is_none_or(|nav| {
            nav.waypoints
                .last()
                .is_some_and(|&end| distance_squared(self.pose.position, end) < 0.1 * 0.1)
        })
    }

    /// `isAtAssignedTaskTarget`: неподвижность или конец пути проверяются раньше расстояния.
    pub(super) fn is_at_work_target(&self, center: PlanePoint, exact: PlanePoint) -> bool {
        self.stopped_or_at_walk_end()
            && (distance_squared(self.pose.position, center) < 0.5
                || distance_squared(self.pose.position, exact) < 0.25 * 0.25)
    }

    pub(super) fn stop_navigation(&mut self) {
        self.navigation = None;
        self.steering = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatureOrder {
    Moving,
    AttackDoor(WorldDoorId),
    Unreachable,
    WaitingForRetry,
    AtWorkPosition,
    Unavailable,
}

pub(super) struct CreatureAgent {
    movement: Navigable,
    enemy_owners: Vec<u8>,
    /// Ведомый в партии идёт за лидером и двери не ломает (N14).
    party_follower: bool,
    /// Туннелирование (`Tunneller`/`PartyController`): герой-рабочий
    /// в одиночку или партия с доступными рабочими.
    tunnel: bool,
}

impl NavigationAgent for CreatureAgent {
    fn movement(&self) -> Navigable {
        self.movement
    }

    fn is_party_follower(&self) -> bool {
        self.party_follower
    }

    fn can_tunnel(&self) -> bool {
        self.tunnel
    }

    fn can_break_door(&self, world: &World, id: WorldDoorId) -> bool {
        if self.party_follower {
            return false;
        }
        world
            .door(id)
            .is_some_and(|door| self.enemy_owners.contains(&door.owner_id) && door.is_breakable())
    }
}

/// Цель задачи из `Thing.GoodCreature`: `SEND_TO_ACTION_POINT` читает
/// action point (`TaskManager.java:1145-1152`), остальные задачи с целью
/// (`KILL_PLAYER`/`KILL_CREATURES`/`STEAL_GOLD`) — игрока
/// (`TaskManager.java:1160-1171`).
pub(super) fn good_creature_objective_target(member: &GoodCreature) -> i32 {
    match member.objective {
        objective::SEND_TO_ACTION_POINT => member.objective_target_action_point_id,
        _ => i32::from(member.objective_target_player_id),
    }
}

struct Placed {
    base: CreatureThing,
    owner: u8,
    corpse: bool,
    dies_instantly: bool,
    /// Задача героя из `Thing.GoodCreature`; у остальных типов — `0`/`NONE`.
    hero_party_id: i32,
    hero_objective_kind: u8,
    hero_objective_target: i32,
    hero_objective_action_point_id: i32,
    hero_objective_player_id: u8,
    /// `ReturnToHeroLair` из флага `RETURN_TO_HERO_LAIR` вещи `GoodCreature`;
    /// у прочих типов вещи — `false`.
    return_to_hero_lair: bool,
    /// `SpawnType.DROP` вещи (`ACT_AS_DROPPED` без `START_AS_DYING`,
    /// `CreaturesController.java:259`): у прочих типов и у павших —
    /// `PLACE`.
    dropped: bool,
    /// `CreatureComponent.tool` из флага `I_AM_A_TOOL` вещи `GoodCreature`
    /// (`flags2` вещи); у прочих типов вещи — `false`.
    tool: bool,
}

/// CreaturesController.getStartingGold: preserve the double operations in
/// order, their truncation to int, and the absence of a cap.
pub(super) fn starting_gold(percent: u16, max_gold: i32) -> i32 {
    (f64::from(percent) * 0.01 * f64::from(max_gold)) as i32
}

impl World {
    pub(super) fn load_creatures(&mut self, kwd: &KwdFile) {
        let (Some(things), Some(definitions)) = (&kwd.things, &kwd.creatures) else {
            return;
        };
        // CreaturesController перебирает Things отдельно по типам в этом порядке.
        let mut groups: [Vec<Placed>; 4] = Default::default();
        for thing in things {
            let (
                group,
                base,
                owner,
                corpse,
                dies_instantly,
                dropped,
                hero_party_id,
                hero_objective_kind,
                hero_objective_target,
                hero_objective_action_point_id,
                return_to_hero_lair,
                tool,
            ) = match thing {
                Thing::GoodCreature(t) => (
                    0,
                    t.base,
                    GOOD_PLAYER_ID as u8,
                    false,
                    t.flags2 & thing_creature_flag2::DIES_INSTANTLY != 0,
                    // `spawnType`: `ACT_AS_DROPPED` без `START_AS_DYING`
                    // — `DROP` (`CreaturesController.java:259`).
                    t.base.flags & thing_creature_flag::ACT_AS_DROPPED != 0
                        && t.base.flags & thing_creature_flag::START_AS_DYING == 0,
                    // Одиночный герой из Things к партии не принадлежит;
                    // вид и цель задачи сохраняются (`Objective` в Java).
                    0,
                    t.objective,
                    good_creature_objective_target(t),
                    t.objective_target_action_point_id,
                    // `spawnCreature(GoodCreature)`: флаг вещи даёт компонент
                    // `ReturnToHeroLair`.
                    t.base.flags & thing_creature_flag::RETURN_TO_HERO_LAIR != 0,
                    // `loadCreatures`: только `GoodCreature` с флагом вещи
                    // `I_AM_A_TOOL` становится Hero Toolbox существом.
                    t.flags2 & thing_creature_flag2::I_AM_A_TOOL != 0,
                ),
                Thing::NeutralCreature(t) => (
                    1,
                    *t,
                    NEUTRAL_PLAYER_ID,
                    false,
                    false,
                    // Тот же расчёт `spawnType` (у NeutralCreature он есть).
                    t.flags & thing_creature_flag::ACT_AS_DROPPED != 0
                        && t.flags & thing_creature_flag::START_AS_DYING == 0,
                    0,
                    0,
                    0,
                    0,
                    false,
                    false,
                ),
                Thing::KeeperCreature(t) if self.players.contains(&t.player_id) => (
                    2,
                    t.base,
                    t.player_id,
                    false,
                    false,
                    t.base.flags & thing_creature_flag::ACT_AS_DROPPED != 0
                        && t.base.flags & thing_creature_flag::START_AS_DYING == 0,
                    0,
                    0,
                    0,
                    0,
                    false,
                    false,
                ),
                Thing::DeadBody(t) if self.players.contains(&t.player_id) => (
                    3,
                    CreatureThing {
                        pos_x: t.pos_x,
                        pos_y: t.pos_y,
                        gold_held: t.gold_held,
                        creature_id: t.creature_id,
                        level: 1,
                        ..Default::default()
                    },
                    t.player_id,
                    true,
                    false,
                    // Труп без флагов — всегда `PLACE`.
                    false,
                    0,
                    0,
                    0,
                    0,
                    false,
                    false,
                ),
                _ => continue,
            };
            groups[group].push(Placed {
                base,
                owner,
                corpse,
                dies_instantly,
                dropped,
                hero_party_id,
                hero_objective_kind,
                hero_objective_target,
                hero_objective_action_point_id,
                hero_objective_player_id: match thing {
                    Thing::GoodCreature(t) => t.objective_target_player_id,
                    _ => 0,
                },
                return_to_hero_lair,
                tool,
            });
        }
        for Placed {
            base,
            owner,
            corpse,
            dies_instantly,
            dropped,
            hero_party_id,
            hero_objective_kind,
            hero_objective_target,
            hero_objective_action_point_id,
            hero_objective_player_id,
            return_to_hero_lair,
            tool,
        } in groups.into_iter().flatten()
        {
            let Some(def) = definitions.get(&base.creature_id) else {
                continue;
            };
            let attrs = super::experience::attributes_at_level(kwd, def, i32::from(base.level));
            let maximum = attrs.max_health;
            let mut current = maximum * base.initial_health / 100;
            let condition = if corpse {
                CreatureCondition::Dead
            } else if base.flags & thing_creature_flag::START_AS_DYING != 0 {
                current = current.min(maximum / 6);
                if dies_instantly || matches!(base.creature_id, 21 | 28 | 29) || current <= 0 {
                    CreatureCondition::Dead
                } else {
                    CreatureCondition::Unconscious
                }
            } else {
                CreatureCondition::Mobile
            };
            // У трупа регенерации нет.
            let own_land_health_increase = if condition == CreatureCondition::Dead {
                0
            } else {
                attrs.own_land_health_increase
            };
            // `Peaceful` получают только расставленные в редакторе существа
            // без `WILL_FIGHT`; спавн из Graveyard его не добавляет.
            let peaceful = !corpse && base.flags & thing_creature_flag::WILL_FIGHT == 0;
            let id = self.push_creature(
                kwd,
                def,
                &base,
                owner,
                condition,
                peaceful,
                dies_instantly,
                attrs,
                current,
                maximum,
                own_land_health_increase,
                hero_party_id,
                hero_objective_kind,
                hero_objective_target,
                return_to_hero_lair,
                tool,
                None,
            );
            self.creatures[id.0].hero_objective_action_point_id = hero_objective_action_point_id;
            self.creatures[id.0].hero_objective_player_id = hero_objective_player_id;
            if dropped {
                // `SpawnType.DROP`: чужая Тюрьма/Пыточная по месту вещи
                // (`getCreatureStateByMapLocation`).
                self.apply_creature_drop_state(kwd, id);
            }
        }
    }

    /// Общая сборка `WorldCreature` для загрузки (`load_creatures`) и
    /// внутреннего спавна (`spawn_creature`). Поля повторяют
    /// `CreaturesController.loadCreature`.
    #[allow(clippy::too_many_arguments)]
    fn push_creature(
        &mut self,
        kwd: &KwdFile,
        def: &Creature,
        base: &CreatureThing,
        owner: u8,
        condition: CreatureCondition,
        peaceful: bool,
        dies_instantly: bool,
        attrs: super::experience::LevelAttributes,
        current: i32,
        maximum: i32,
        own_land_health_increase: i32,
        hero_party_id: i32,
        hero_objective_kind: u8,
        hero_objective_target: i32,
        return_to_hero_lair: bool,
        tool: bool,
        identity: Option<(String, String)>,
    ) -> WorldCreatureId {
        let id = WorldCreatureId(self.creatures.len());
        let (name, blood_type) = identity.unwrap_or_else(|| creature_identity(&mut self.utils_random));
        self.creatures.push(WorldCreature {
                creature_id: base.creature_id,
                name,
                blood_type,
                owner_id: owner,
                // `CreaturesController`: `Owner(ownerId, ownerId)`; пленника
                // переводит под контроль держателя (`CreatureImprisoned`).
                control_id: owner,
                imprisoned: false,
                tortured: false,
                can_be_slapped: def.has_flag(creature_flag::CAN_BE_SLAPPED),
                immune_to_turncoat: def.has_flag(creature_flag::IS_IMMUNE_TO_TURNCOAT),
                turncoat: None,
                frozen: None,
                poisoned: None,
                armour: None,
                invulnerable: None,
                invisible: None,
                on_fire: None,
                chicken_end: None,
                summoned_reaper: None,
                portal_attracted: false,
                level: base.level,
                height: attrs.height,
                experience: 0,
                // `setAttributesByLevel` при создании существа
                experience_to_next_level: attrs.experience_to_next_level,
                experience_per_second: attrs.experience_per_second,
                experience_per_tick_training: attrs.experience_per_tick_training,
                experience_work_time: None,
                training_task: false,
                training_started: false,
                combat_pit_room: None,
                trigger_id: (base.trigger_id != 0).then_some(base.trigger_id),
                condition,
                // An editor creature that dies immediately also gets Death(now).
                dead_body_since: (condition == CreatureCondition::Dead).then_some(self.game_time),
                removed: false,
                health: (condition != CreatureCondition::Dead)
                    .then_some(Health { current, maximum }),
                gold: starting_gold(base.gold_held, attrs.max_gold),
                max_gold: attrs.max_gold,
                efficiency: 80, // CreaturesController устанавливает CreatureEfficiency при создании.
                hand_carried: false,
                slap_started_at: None,
                slap_work_bonus: false,
                slap_speed_until: None,
                slap_damage: i32::from(def.attributes.slap_damage),
                anger_slap: i32::from(def.attributes.anger_slap),
                time_sleep: def.attributes.time_sleep,
                worker: def.has_flag(creature_flag::IS_WORKER),
                can_be_picked_up: def.has_flag(creature_flag::CAN_BE_PICKED_UP),
                peaceful,
                research_per_tick: attrs.research_per_tick,
                mana_gen_prayer: attrs.mana_gen_prayer,
                mana_generation: if kwd.imp_id == Some(base.creature_id) {
                    super::mana::MANA_GENERATION_IMP
                } else {
                    0
                },
                call_to_arms: None,
                follow_target: None,
                manufacture_per_tick: attrs.manufacture_per_tick,
                decompose_value: attrs.decompose_value,
                torture_time_to_convert: attrs.torture_time_to_convert,
                possession_mana_cost: attrs.possession_mana_cost,
                party_id: None,
                is_leader: false,
                hero_party_id,
                hero_party_member_index: 0,
                hero_follower: false,
                hero_objective_kind,
                hero_objective_target,
                hero_objective_action_point_id: 0,
                hero_objective_player_id: 0,
                waypoint_destination: None,
                waypoint_step: None,
                hero_march: None,
                gold_theft: None,
                player_objective: None,
                return_to_hero_lair,
                tool,
                possessed_movement: None,
                pose: Pose {
                    position: [base.pos_x as f32, base.pos_y as f32],
                    rotation: 0.0,
                },
                base_speed: attrs.speed,
                movement: Navigable {
                    owner_id: owner,
                    can_move_diagonally: true,
                    can_fly: def.has_flag(creature_flag::CAN_FLY),
                    can_walk_on_water: def.has_flag(creature_flag::CAN_WALK_ON_WATER),
                    can_walk_on_lava: def.has_flag(creature_flag::CAN_WALK_ON_LAVA),
                    can_break_doors: false,
                },
                fighter: def.fight_style != 0,
                navigation: None,
                retry: None,
                steering: None,
                last_tile: position_tile([base.pos_x as f32, base.pos_y as f32]),
                research_work: None,
                train_work: None,
                manufacture_work: None,
                battle_member: None,
                hauled_by: None,
                casino_big_winner: None,
                gamble_work: None,
                collect_work: None,
                tortured_info: None,
                imprisoned_health_check: None,
                torture_work: None,
                pray_work: None,
                guard_work: None,
                ai_dropped_at: Some(self.game_time),
                ai_was_falling: false,
                ai_mood_seen: 0,
                pending_sacrifice: false,
                no_prisoner_mask: 0,
                research_job_picked_at: None,
                ai_state: None,
                recorded_state: None,
                state_started_at: 0.0,
                // CreaturesController: голод только при hungerFill > 0, отсчёт с момента появления
                hunger: (def.attributes.hunger_fill > 0).then(|| super::CreatureHunger::new(self.game_time, 0)),
                hunger_fill: attrs.hunger_fill,
                eat_work: None,
                // CreaturesController: сон только при timeSleep > 0, без кровати
                sleep: (def.attributes.time_sleep > 0)
                    .then(|| super::CreatureSleep::new(self.game_time)),
                lair_work: None,
                pay: attrs.pay,
                creature_pay: None,
                pay_work: None,
                motionless: 0.0,
                dig_work: None,
                haul_work: None,
                worker_motionless: None,
                worker_lost_task: false,
                damage: None,
                recuperating: None,
                own_land_health_increase,
                dies_instantly: dies_instantly || matches!(base.creature_id, 21 | 28 | 29),
                // CreaturesController: настроение у каждого существа, гнева нет
                mood: (condition != CreatureCondition::Dead).then(super::CreatureMood::default),
                mood_work: None,
                mood_job: (f64::NEG_INFINITY, f64::NEG_INFINITY),
                falling: false,
                fall: None,
                fall_recovery: None,
                landed_pending_idle: false,
                lair_rest_on_landing: false,
                stun_duration: def.attributes.stun_duration,
                kill_player: None,
                senses: (condition != CreatureCondition::Dead).then_some(super::combat::Senses {
                    hear: attrs.distance_can_hear,
                    see: def.attributes.distance_can_see,
                }),
                threat: attrs.threat,
                fear: attrs.fear,
                fearless: def.has_flag(creature_flag::IS_FEARLESS),
                run_speed: attrs.run_speed,
                melee: super::combat::MeleeAttack {
                    damage: attrs.melee_damage,
                    recharge: attrs.melee_recharge,
                    range: def.melee_range,
                    started_at: None,
                    swipe: false,
                },
                melee_hit: None,
                // startDying: здоровье — оставшиеся такты умирания, отсчёт с
                // нулевого игрового времени загрузки
                unconscious_since: (condition == CreatureCondition::Unconscious).then(|| {
                    let tps = f64::from(kwd.level.as_ref().map_or(30, |level| level.ticks_per_sec).max(1));
                    let duration = super::pay::misc_value(kwd, MiscType::CreatureDyingStateDurationSeconds);
                    f64::from(current) / tps - duration
                }),
                attack_target: None,
                heart_attack_target: None,
                attack_door: None,
                back_off: None,
                spellbook: Vec::new(),
                cast_pending: None,
            });
        // `CreaturesController.createCreature`: заклинания по уровню;
        // общий конструктор загрузки и `spawn_creature`.
        self.set_spells(kwd, id);
        // `PayDaySystem.skipPayDayIfTooLate` смотрит только на существ,
        // добавленных с прошлого такта (Java `getAddedEntities`).
        self.note_payday_added(id);
        id
    }

    /// Порт `CreaturesController.spawnCreature(short, short, int, Vector2f,
    /// SpawnType)`: внутренний спавн существа по определению из KWD.
    /// `None`, если вида нет в каталоге (`kwdFile.getCreature` вернул бы
    /// `null`). Как и Java, создаёт здоровое существо нужного уровня без
    /// золота и триггера; начальное состояние и поза — по `kind`
    /// (`setCreatureStateAndPosition`, :446-469): `ENTRANCE` —
    /// `ENTERING_DUNGEON` на месте спавна, `CONJURE` — падение
    /// `CONJURED` с `DROP_HEIGHT` без автомата, `PLACE`/`DROP` —
    /// автомата нет до первого такта.
    ///
    /// Склепы и вместимость Кладбища — `world/graveyard.rs`
    /// (`construct_one_graveyard_crypts`, `corpse_capacity_for_room`).
    pub(crate) fn spawn_creature(
        &mut self,
        kwd: &KwdFile,
        creature_id: i16,
        owner_id: u8,
        position: [f32; 2],
        level: u8,
        kind: SpawnKind,
    ) -> Option<WorldCreatureId> {
        self.spawn_creature_with_identity(kwd, creature_id, owner_id, position, level, kind, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_creature_with_identity(
        &mut self,
        kwd: &KwdFile,
        creature_id: i16,
        owner_id: u8,
        position: [f32; 2],
        level: u8,
        kind: SpawnKind,
        identity: Option<(String, String)>,
    ) -> Option<WorldCreatureId> {
        let def = kwd.creatures.as_ref()?.get(&creature_id)?;
        let base = CreatureThing {
            creature_id,
            pos_x: position[0] as i32,
            pos_y: position[1] as i32,
            level,
            initial_health: 100,
            ..CreatureThing::default()
        };
        let attrs = super::experience::attributes_at_level(kwd, def, i32::from(level));
        let maximum = attrs.max_health;
        let current = maximum * base.initial_health / 100;
        let own_land_health_increase = attrs.own_land_health_increase;
        let id = self.push_creature(
            kwd,
            def,
            &base,
            owner_id,
            CreatureCondition::Mobile,
            false,
            false,
            attrs,
            current,
            maximum,
            own_land_health_increase,
            // Внутренний спавн (`spawnCreature(short, ...)` в Java) задачи
            // не назначает; партию и задачу ставит вызывающий (`spawnHeroParty`).
            // `tool` здесь не ставится: в Java его задаёт только загрузка
            // `GoodCreature` (`loadCreatures`).
            0,
            objective::NONE,
            0,
            false,
            false,
            identity,
        );
        self.creatures[id.0].pose.position = position;
        // `setCreatureStateAndPosition`: `ENTRANCE` — `CreatureAi` в
        // `ENTERING_DUNGEON` с момента спавна (центр портала — позиция
        // спавна; сдвиг на `PORTAL_ENTRANCE` применит завершение входа),
        // `CONJURE` — без `CreatureAi` и с `CreatureFall(CONJURED)` на
        // высоте `DROP_HEIGHT` (`Position` в :395), `PLACE`/`DROP` авто-
        // мат здесь не получают (`PLACE` = `IDLE` в Java; `DROP` —
        // состояние по месту: чужая Тюрьма/Пыточная, порт —
        // `apply_creature_drop_state`).
        match kind {
            SpawnKind::Entrance => {
                let creature = &mut self.creatures[id.0];
                creature.ai_state = Some(AiState::EnteringDungeon);
                creature.recorded_state = Some(AiState::EnteringDungeon);
                creature.state_started_at = self.game_time;
            }
            SpawnKind::Conjure => {
                let creature = &mut self.creatures[id.0];
                creature.fall = Some(CreatureFall {
                    fall_type: FallType::Conjured,
                    height: DROP_HEIGHT,
                });
                creature.falling = true;
            }
            SpawnKind::Place => {}
            SpawnKind::Drop => {
                // `getCreatureStateByMapLocation` (:524-553): чужая
                // Тюрьма (клетка) или Пыточная (свободное устройство)
                // помечает по месту спавна.
                self.apply_creature_drop_state(kwd, id);
            }
        }
        Some(id)
    }

    /// CreaturesController.turnCreatureIntoAnother: replace the entity so
    /// the old tasks, effects, attacks and stats cannot follow it. The
    /// identity and authored trigger belong to the new level-one creature.
    pub(super) fn turn_creature_into_another(
        &mut self,
        kwd: &KwdFile,
        old_id: WorldCreatureId,
        owner: u8,
        creature_id: i16,
    ) -> Option<WorldCreatureId> {
        kwd.creatures.as_ref()?.get(&creature_id)?;
        let old = self.creatures.get(old_id.0).filter(|old| old.has_map_position())?;
        let pose = old.pose;
        let trigger_id = old.trigger_id;
        let identity = (old.name.clone(), old.blood_type.clone());

        self.remove_prisoner_storage(old_id);
        self.creature_attackers.remove(&old_id);
        self.remove_creature(kwd, old_id);

        let created = self.spawn_creature_with_identity(
            kwd, creature_id, owner, pose.position, 1, SpawnKind::Place, Some(identity),
        )?;
        let creature = &mut self.creatures[created.0];
        creature.pose.rotation = pose.rotation;
        creature.trigger_id = trigger_id;
        Some(created)
    }

    /// Порт `GameWorldController.canPickUpEntity` +
    /// `EntityPickupValidator.isValidOwner` для существа: поднять может
    /// контролёр (`controlId` — у пленника это держатель, не владелец;
    /// нейтрального исключения у существ нет — оно только для объектов).
    /// Герой-`tool` из Hero Toolbox — любой хранитель
    /// (`player_id >= KEEPER1`). Активный `Turncoat` не поднимается
    /// никем. Тайл под туманом для этого игрока недоступен.
    fn creature_pickable_for_player(
        creature: &WorldCreature,
        player_id: u8,
        tile_visible: bool,
    ) -> bool {
        if !tile_visible {
            return false;
        }
        let owner_ok = creature.control_id == player_id
            || (creature.tool && player_id >= KEEPER1_ID as u8);
        owner_ok
            && creature.turncoat.is_none()
            && creature.can_be_picked_up
            && creature.condition == CreatureCondition::Mobile
            && creature.health.is_some()
            && !creature.hand_carried
            && !creature.falling
            && !creature.pending_sacrifice
            && !creature.removed
    }

    /// Поднять живое существо рукой по тайлу (первое подходящее на
    /// тайле, как раньше); ядро — [`Self::take_hand_creature_by_id`].
    /// Сигнатура сохранена для ИИ-вызывающих (`ai_carry` и др.).
    pub fn take_hand_creature_at(&mut self, tile: (u16, u16), player_id: u8) -> Option<WorldCreatureId> {
        let tile_visible = self.is_visible_for(player_id, tile.0, tile.1);
        let id = self.creatures.iter().enumerate().find_map(|(index, creature)| {
            let point = position_tile(creature.pose.position)?;
            (point == tile
                && Self::creature_pickable_for_player(creature, player_id, tile_visible))
                .then_some(WorldCreatureId(index))
        })?;
        self.take_hand_creature_by_id(player_id, id)
    }

    /// Поднять существо рукой по его id (порт той же проверки
    /// `GameWorldController.canPickUpEntity`, что и у тайловой версии;
    /// `KwdFile` не нужен — туман и флаги берутся из состояния мира).
    pub fn take_hand_creature_by_id(
        &mut self,
        player_id: u8,
        id: WorldCreatureId,
    ) -> Option<WorldCreatureId> {
        let creature = self.creatures.get(id.0)?;
        let tile = position_tile(creature.pose.position)?;
        let tile_visible = self.is_visible_for(player_id, tile.0, tile.1);
        if !Self::creature_pickable_for_player(creature, player_id, tile_visible) {
            return None;
        }
        let creature_id = self.creatures[id.0].creature_id;
        let position = self.creatures[id.0].pose.position;
        if self.creatures[id.0].tortured_info.is_some() {
            self.leave_device(id);
        }
        if self.creatures[id.0].imprisoned {
            // GameWorldController.putToKeeperHand also removes RoomPrisonerControl storage.
            self.remove_prisoner_storage(id);
        }
        // Порт `CreatureController.pickUpCreature`: статистика поднятий.
        self.player_stats_mut(player_id)
            .creature_picked_up_id(creature_id);
        let creature = &mut self.creatures[id.0];
        creature.hand_carried = true;
        creature.pending_sacrifice = false;
        creature.lair_rest_on_landing = false;
        // Порт `GameWorldController.putToKeeperHand`: автомат и всё, что
        // он вёл (задачу снимает ИИ при виде пропавшего `CreatureAi`, в
        // Rust — здесь, чтобы резервы комнат не зависали), цель и боец
        // снимаются; плен/пытка в руке не держатся (повторный статус
        // ставит только сброс в тюрьму/Пыточную).
        creature.clear_tasks();
        creature.stop_navigation();
        creature.ai_state = None;
        creature.recorded_state = None;
        creature.attack_target = None;
        creature.heart_attack_target = None;
        creature.attack_door = None;
        creature.back_off = None;
        creature.cast_pending = None;
        // Pickup cancels the hit, not the CreatureMeleeAttack cooldown.
        creature.melee_hit = None;
        creature.combat_pit_room = None;
        creature.recuperating = None;
        creature.imprisoned = false;
        creature.tortured = false;
        creature.tortured_info = None;
        creature.hauled_by = None;
        creature.follow_target = None;
        creature.call_to_arms = None;
        // `GameWorldController.pickUpEntity`: `PICKED_UP` о существе.
        self.emit_game_event(
            GameEvent::new(GameEventType::PickedUp).about_creature(id, creature_id, position),
        );
        Some(id)
    }

    /// Pure query shared by the hand HUD and the authoritative drop command.
    pub fn hand_creature_drop_valid(&self, id: WorldCreatureId, tile: (u16,u16), player_id: u8) -> bool {
        self.creatures.get(id.0).is_some_and(|creature| creature.hand_carried
            && self.creature_can_be_dropped(tile, creature.worker, player_id, creature.tool)
            && !self.drop_is_blocked(tile, !creature.worker))
    }

    /// Порт `DropValidator.canDrop` для существа: не SOLID, своя `OWNABLE`-земля;
    /// рабочий — ещё ничейная/нейтральная земля без воды и лавы.
    /// Герой-`tool` дополнительно возвращается на Hero Lair (terrain 35).
    fn creature_can_be_dropped(
        &self,
        tile: (u16, u16),
        worker: bool,
        player_id: u8,
        tool: bool,
    ) -> bool {
        let Some(state) = self.tile(tile.0, tile.1) else {
            return false;
        };
        let flags = self
            .hand_catalog
            .terrain_flags
            .get(&state.terrain_id)
            .copied()
            .unwrap_or(0);
        if flags & terrain_flag::SOLID != 0 {
            return false;
        }
        // `DropValidator.canDrop`: `tool && terrain == HERO_LAIR_TERRAIN_ID`.
        if tool && state.terrain_id == HERO_LAIR_TERRAIN_ID {
            return true;
        }
        if state.owner_id == player_id && flags & terrain_flag::OWNABLE != 0 {
            return true;
        }
        if worker {
            let unclaimed = flags & terrain_flag::OWNABLE == 0
                || state.owner_id == super::NEUTRAL_PLAYER_ID;
            return unclaimed
                && flags & terrain_flag::WATER == 0
                && flags & terrain_flag::LAVA == 0;
        }
        false
    }

    /// Комната и её определение под тайлом (порт `roomController` из
    /// `GameWorldController.dropCreature`).
    fn room_at_tile(
        &self,
        tile: (u16, u16),
    ) -> Option<(&super::RoomInstance, &ok_assets::kwd::catalog::Room)> {
        let state = self.tile(tile.0, tile.1)?;
        let room = self.rooms.get(state.room_id? as usize)?;
        let definition = self
            .hand_catalog
            .room_defs_by_terrain
            .get(&room.terrain_id)?;
        Some((room, definition))
    }

    /// Особый эффект сброса (`GameWorldController.dropCreature`, Java
    /// 1399-1449). Порядок проверок повторяет оригинал: Храм, Портал,
    /// плен/пытки, Арена.
    fn drop_room_effect(
        &self,
        tile: (u16, u16),
        creature_owner_id: u8,
        creature_id: i16,
        worker: bool,
    ) -> DropRoomEffect {
        let Some((room, definition)) = self.room_at_tile(tile) else {
            return DropRoomEffect::None;
        };
        // Порт `roomController instanceof TempleController && isSacrificePool`.
        // `TempleController.isSacrificePool` — именно `insideCoordinates`
        // (окружённые со всех сторон тайлы), а не вся комната.
        if definition.name.eq_ignore_ascii_case("Temple")
            && room.inside_coordinates().contains(&tile)
        {
            return DropRoomEffect::Sacrifice;
        }
        // Порт `ThreeByThreeController.isLeavingDungeon`: только середина
        // собственного Портала, и бесы остаются в подземелье.
        let imp = self.hand_catalog.imp_creature_id == Some(creature_id);
        if definition.tile_construction == TileConstruction::ThreeByThree
            && !imp
            && room.owner_id == creature_owner_id
            && room.center() == Some((i32::from(tile.0), i32::from(tile.1)))
        {
            return DropRoomEffect::Portal;
        }
        // Порт `getCaptiveState`: TORTUREE проверяется раньше PRISONER.
        if definition.name.eq_ignore_ascii_case("Torture Chamber") {
            // Своего беса Комната Пыток не пытает.
            if imp && room.owner_id == creature_owner_id {
                return DropRoomEffect::None;
            }
            let Some(room_index) = self.tile(tile.0, tile.1).and_then(|state| state.room_id) else {
                return DropRoomEffect::None;
            };
            if !room.destroyed {
                if let Some(device) = self.free_torture_device(room_index, definition, tile) {
                    return DropRoomEffect::Torture { room: room_index, device };
                }
            }
            // Full: no captive state/control is installed.
            return DropRoomEffect::None;
        }
        if definition.name.eq_ignore_ascii_case("Prison")
            && room.inside_coordinates().contains(&tile)
        {
            if room.owner_id != creature_owner_id {
                return DropRoomEffect::Prisoner { control_id: room.owner_id };
            }
            return DropRoomEffect::ReleasePrisoner;
        }
        // Порт `CombatPitController.addFighter`: рабочие не дерутся.
        if definition.name.eq_ignore_ascii_case("Combat Pit")
            && !worker
            && room.inside_coordinates().contains(&tile)
        {
            if let Some(index) = self.tile(tile.0, tile.1).and_then(|tile| tile.room_id) {
                return DropRoomEffect::PitFighter { control_id: room.owner_id, room: index };
            }
        }
        DropRoomEffect::None
    }

    /// Сбросить существо из руки на тайл карты. Владелец — локальный игрок.
    pub fn drop_hand_creature_at(&mut self, id: WorldCreatureId, tile: (u16, u16)) -> bool {
        self.drop_hand_creature_at_for_player(id, tile, KEEPER1_ID as u8)
    }

    /// Порт `GameWorldController.drop` для существа с проверками
    /// `DropValidator.canDrop`/`isBlocked`.
    pub fn drop_hand_creature_at_for_player(
        &mut self,
        id: WorldCreatureId,
        tile: (u16, u16),
        player_id: u8,
    ) -> bool {
        self.drop_hand_creature_at_position_for_player(
            id, tile, [f32::from(tile.0), f32::from(tile.1)], player_id,
        )
    }

    /// As in GameWorldController.drop(), validate against the picked tile but
    /// place the creature at the ray hit. The tile alone cannot recover X/Z.
    /// Human input has the catalog available and commits temple offerings
    /// in the same action, like GameWorldController.dropCreature.
    pub fn drop_hand_creature_with_catalog(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        tile: (u16, u16),
        position: [f32; 2],
        player_id: u8,
    ) -> bool {
        if !self.drop_hand_creature_at_position_for_player(id, tile, position, player_id) {
            return false;
        }
        if self.creatures[id.0].pending_sacrifice {
            self.sacrifice_one(kwd, id);
        }
        true
    }

    pub fn drop_hand_creature_at_position_for_player(
        &mut self,
        id: WorldCreatureId,
        tile: (u16, u16),
        position: [f32; 2],
        player_id: u8,
    ) -> bool {
        if !position.iter().all(|v| v.is_finite()) || tile.0 >= self.width || tile.1 >= self.height {
            return false;
        }
        if !self.hand_creature_drop_valid(id, tile, player_id) {
            return false;
        }
        let creature = &self.creatures[id.0];
        let worker = creature.worker;
        let owner_id = creature.owner_id;
        let creature_id = creature.creature_id;
        // Порт `GameWorldController.dropCreature`: особые комнаты — Храм,
        // Портал, Тюрьма/Пытки, Арена.
        let effect = self.drop_room_effect(tile, owner_id, creature_id, worker);
        let lair_rest = matches!(effect, DropRoomEffect::None)
            && creature.sleep.is_some()
            && self.tile(tile.0, tile.1).and_then(|tile| tile.room_id).is_some_and(|room| {
                self.lairs.contains_key(&room)
                    && self.rooms.get(room as usize)
                        .is_some_and(|state| !state.destroyed && state.owner_id == owner_id)
            });

        // Java posts the drop before changing captive state, emitting any
        // landing event or removing a temple offering.
        self.emit_game_event(
            GameEvent::new(GameEventType::Dropped).about_creature(id, creature_id, position),
        );
        let electrocutable = self.hand_catalog.electrocutable_creatures.contains(&creature_id);
        let creature = &mut self.creatures[id.0];
        creature.lair_rest_on_landing = lair_rest;
        creature.pose.position = position;
        // Java installs Position(0, ...) except on a torture device, which
        // overrides the rotation in place_torture_victim below.
        creature.pose.rotation = 0.0;
        creature.hand_carried = false;
        creature.fall_recovery = None;
        creature.stop_navigation();
        // `tortureOrImprisonment`: падения нет, `CreatureFallSystem` не
        // объявит касание пола, Java шлёт `CREATURE_LAND` сразу.
        let mut no_fall_landing = false;
        match effect {
            // An offering has no landing event. The catalog-aware hand
            // entry point commits it immediately while AI may defer it.
            DropRoomEffect::Sacrifice => {
                creature.falling = false;
                creature.fall = None;
                creature.pending_sacrifice = true;
                creature.combat_pit_room = None;
            }
            // Порт `tortureOrImprisonment`: без падения, на полу комнаты.
            DropRoomEffect::Prisoner { control_id } => {
                no_fall_landing = true;
                creature.falling = false;
                creature.fall = None;
                creature.control_id = control_id;
                creature.imprisoned = true;
                creature.tortured = false;
                creature.combat_pit_room = None;
            }
            DropRoomEffect::Torture { room, device } => {
                no_fall_landing = true;
                creature.falling = false;
                creature.fall = None;
                creature.imprisoned = false;
                creature.combat_pit_room = None;
                self.place_torture_victim(room, id, device, electrocutable);
            }
            // Порт `ThreeByThreeController.isLeavingDungeon` +
            // `CreatureFall(PORTAL_DROP)`: проваливается и уходит из мира
            // (удаление — существующий C6 в `tick_creature_fall`).
            DropRoomEffect::Portal => {
                creature.control_id = owner_id;
                creature.fall = Some(CreatureFall {
                    fall_type: FallType::PortalDrop,
                    height: DROP_HEIGHT,
                });
                creature.falling = true;
            }
            // Порт `CombatPitController.addFighter`: флаг бойца и контроль
            // хранителя Арены; падение обычное (`DROPPED`).
            DropRoomEffect::PitFighter { control_id, room } => {
                creature.combat_pit_room = Some(room);
                creature.control_id = control_id;
                creature.fall = Some(CreatureFall {
                    fall_type: FallType::Dropped,
                    height: DROP_HEIGHT,
                });
                creature.falling = true;
            }
            // Своя тюрьма: освобождение (порт не-пленного ветвления
            // `getCaptiveState` + `Owner(ownerId, ownerId)`).
            DropRoomEffect::ReleasePrisoner => {
                creature.imprisoned = false;
                creature.tortured = false;
                creature.control_id = owner_id;
                creature.combat_pit_room = None;
                creature.fall = Some(CreatureFall {
                    fall_type: FallType::Dropped,
                    height: DROP_HEIGHT,
                });
                creature.falling = true;
            }
            DropRoomEffect::None => {
                // Обычная земля/комната: контроль возвращается владельцу,
                // `CreatureFall(DROPPED)` роняет существо с оглушением.
                creature.control_id = owner_id;
                creature.combat_pit_room = None;
                creature.fall = Some(CreatureFall {
                    fall_type: FallType::Dropped,
                    height: DROP_HEIGHT,
                });
                creature.falling = true;
            }
        }
        if no_fall_landing {
            // `GameWorldController.drop`: `CREATURE_LAND` на месте сброса.
            self.emit_game_event(
                GameEvent::new(GameEventType::CreatureLand).about_creature(
                    id,
                    creature_id,
                    position,
                ),
            );
        }
        // Порт `CreatureController.dropCreature`: статистика сбросов.
        self.player_stats_mut(owner_id)
            .creature_dropped_id(creature_id);
        true
    }

    /// Существо в руке следует за курсором: позиция обновляется каждый кадр.
    pub fn carry_hand_creature_to(&mut self, id: WorldCreatureId, position: [f32; 2]) {
        if let Some(creature) = self.creatures.get_mut(id.0) {
            if creature.hand_carried {
                creature.pose.position = position;
            }
        }
    }

    pub fn creature_is_hand_carried(&self, id: WorldCreatureId) -> bool {
        self.creatures.get(id.0).is_some_and(|creature| creature.hand_carried && !creature.removed)
    }

    pub fn creatures(&self) -> impl Iterator<Item = (WorldCreatureId, &WorldCreature)> {
        self.creatures
            .iter()
            .enumerate()
            .filter(|(_, creature)| !creature.removed)
            .map(|(id, creature)| (WorldCreatureId(id), creature))
    }

    pub fn creature(&self, id: WorldCreatureId) -> Option<&WorldCreature> {
        self.creatures.get(id.0)
    }

    /// `CreatureController.getCreatureId`: id типа существа по его
    /// стабильной ссылке (`GameEvent.targetId` в Java — тип, не экземпляр).
    pub(crate) fn creature_type_id(&self, id: WorldCreatureId) -> Option<i16> {
        self.creatures.get(id.0).map(|creature| creature.creature_id)
    }

    /// `CreatureController.getSideId`: сторона существа с учётом `Turncoat`.
    /// Общая точка для проверок вражды/союза (`combat.is_enemy`/`is_ally`).
    pub fn creature_side_id(&self, id: WorldCreatureId) -> u8 {
        self.creatures
            .get(id.0)
            .map_or(NEUTRAL_PLAYER_ID, WorldCreature::side_id)
    }

    /// Порт `CreatureController.setPlayerObjective` (`MAKE_OBJECTIVE`):
    /// объектив игрока на существо (`PLAYER_OBJECTIVE_*`); `None` — Off.
    /// Вызывает авторитетный сценарный триггер `MAKE_OBJECTIVE`.
    /// `false` — существа нет или оно удалено.
    pub fn set_player_objective(
        &mut self,
        id: WorldCreatureId,
        objective: Option<u8>,
    ) -> bool {
        let Some(creature) = self.creatures.get_mut(id.0) else {
            return false;
        };
        if creature.removed {
            return false;
        }
        creature.player_objective = objective;
        true
    }

    /// `CreatureController.setWillFight`: `will_fight` снимает `Peaceful`,
    /// иначе ставит его (действие триггеров `SET_FIGHT_FLAG`).
    pub fn set_creature_will_fight(&mut self, id: WorldCreatureId, will_fight: bool) {
        if let Some(creature) = self.creatures.get_mut(id.0) {
            if !creature.removed {
                creature.peaceful = !will_fight;
            }
        }
    }

    /// `CreatureController.turncoat`: наложить `Turncoat` на `duration`
    /// игровых секунд. Иммунные к заклинанию существа его не получают.
    pub fn turncoat_creature(
        &mut self,
        id: WorldCreatureId,
        player_id: u8,
        duration: f64,
    ) -> bool {
        let Some(creature) = self.creatures.get(id.0) else {
            return false;
        };
        if creature.removed || creature.immune_to_turncoat {
            return false;
        }
        // `gameTimer.getGameTime() + duration`; часы TurncoatSystem — те же,
        // что у SlapSystem (`self.game_time`).
        let end_time = self.game_time + duration;
        self.creatures[id.0].turncoat = Some(Turncoat { player_id, end_time });
        true
    }

    /// `TurncoatSystem.processTick`: снять `Turncoat` по истечении срока, при
    /// потере сознания (`Unconscious`), смерти или удалении существа.
    /// Вызывается из `tick_slap` — в `GameLoopManager` `TurncoatSystem` идёт
    /// сразу после `SlapSystem` и до `HealthSystem`.
    pub(super) fn tick_turncoat(&mut self) {
        let now = self.game_time;
        for creature in &mut self.creatures {
            let Some(turncoat) = creature.turncoat else {
                continue;
            };
            if turncoat.end_time <= now
                || creature.removed
                || creature.health.is_none()
                || creature.condition != CreatureCondition::Mobile
            {
                creature.turncoat = None;
            }
        }
    }

    /// `navigateToAssignedTask`: центр цели (loc) либо более точная рабочая позиция.
    /// Назначение самой задачи и переход к её выполнению делает вызывающий код.
    pub fn navigate_creature_to_work(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        loc: PlanePoint,
        work_position: Option<PlanePoint>,
        face: Option<Point>,
        game_time: f64,
    ) -> CreatureOrder {
        let Some(creature) = self
            .creature(id)
            .filter(|c| c.condition == CreatureCondition::Mobile)
        else {
            return CreatureOrder::Unavailable;
        };
        let Some(target) = position_tile(loc) else {
            return CreatureOrder::Unreachable;
        };
        if creature
            .retry
            .is_some_and(|retry| retry.is_waiting(target, game_time))
        {
            return CreatureOrder::WaitingForRetry;
        }
        let work_position = work_position.filter(|p| *p != loc);
        let (point, tolerance2) = work_position.map_or((loc, 0.5), |p| (p, 0.25 * 0.25));
        if distance_squared(creature.pose.position, point) < tolerance2 {
            return CreatureOrder::AtWorkPosition;
        }
        self.navigate_creature(
            kwd,
            id,
            RouteRequest {
                target,
                face,
                work_position,
            },
            game_time,
        )
    }

    /// `createNavigation`: создать путь или отдать контроллеру ближайшую дверь.
    pub fn navigate_creature(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        request: RouteRequest,
        game_time: f64,
    ) -> CreatureOrder {
        let Some(creature) = self
            .creature(id)
            .filter(|c| c.condition == CreatureCondition::Mobile)
        else {
            return CreatureOrder::Unavailable;
        };
        let position = creature.pose.position;
        let plan = PathFinder::new(self, kwd, self.walking_agent(kwd, creature))
            .plan_movement(position, request);
        let creature = &mut self.creatures[id.0];
        match plan {
            RoutePlan::Unreachable => {
                creature.retry = Some(PathRetry {
                    goal: request.target,
                    failed_at: game_time,
                });
                CreatureOrder::Unreachable
            }
            RoutePlan::AttackDoor(door) => {
                // `createNavigation` в Java при двери на первом шаге сразу
                // вызывает `attackDoor` и не создаёт путь.
                let creature = &mut self.creatures[id.0];
                creature.navigation = None;
                creature.attack_door = Some(door);
                self.attack_door_now(id, door, game_time);
                CreatureOrder::AttackDoor(door)
            }
            RoutePlan::Navigate(route) => {
                creature.navigation = Some(route);
                CreatureOrder::Moving
            }
        }
    }

    /// Туннель допустим в плане KillPlayer, но не в приказе идти по маршруту.
    pub(super) fn walking_agent(&self, kwd: &KwdFile, creature: &WorldCreature) -> CreatureAgent {
        let mut agent = self.creature_agent(kwd, creature);
        agent.tunnel = false;
        agent
    }

    fn movement_at_creature(&self, kwd: &KwdFile, creature: &WorldCreature) -> Navigable {
        let position = creature.pose.position;
        let mut movement = creature.movement;
        // Существо, сброшенное в жидкость, должно суметь выбраться из неё.
        let tile = position_tile(position).and_then(|(x, z)| self.tile(x, z));
        if let Some(tile) = tile {
            movement.can_walk_on_water |= Self::has_flag(kwd, tile.terrain_id, terrain_flag::WATER);
            movement.can_walk_on_lava |= Self::has_flag(kwd, tile.terrain_id, terrain_flag::LAVA);
        }
        movement
    }

    pub(super) fn creature_agent(&self, kwd: &KwdFile, creature: &WorldCreature) -> CreatureAgent {
        let mut movement = self.movement_at_creature(kwd, creature);
        // `CreatureController.isEnemy(door)`/`DoorAttackTarget.canBreak`:
        // сторона существа — с учётом `Turncoat` (`side_id`), а не владелец;
        // враг — по рантайм-`Keeper.isEnemy` этой стороны (союзники
        // хранителя сеет триггерный батч). Кандидаты — все владельцы,
        // включая отсутствующих в `players`: дверь чужого владельца,
        // которого нет в списке игроков, ломают так же. Без хранителя
        // стороны врагов нет, как `levelInfo.getPlayer(side) == null`.
        let side_id = creature.side_id();
        let mut enemy_owners = Vec::new();
        if creature.fighter {
            enemy_owners.extend(
                (0..=u8::MAX).filter(|&other| self.is_enemy_owner(side_id, other)),
            );
        }
        // Туннелирование: `KillPlayer.getNavigable` — рабочий герой
        // в одиночку (`Tunneller`, по диагонали не копает), партия —
        // при доступном рабочем (`PartyController.isWorkersAvailable`:
        // живой, недееспособность не в счёт помехой). Гейт одиночного
        // рабочего ограничен геройской стороной/партией: в Java
        // `Tunneller` применяется только в планировании `KillPlayer`,
        // а агент здесь ведёт и обычное руление (бес имперца сквозь
        // скалу в Java не прокладывается). По диагонали в туннельном
        // режиме не ходит никто (`PartyController.canMoveDiagonally`).
        let hero_worker = creature.worker
            && (i16::from(creature.owner_id) == GOOD_PLAYER_ID || creature.party_id.is_some());
        let party_has_worker = creature.party_id.is_some_and(|instance| {
            self.creatures.iter().any(|member| {
                member.party_id == Some(instance) && member.worker && !member.is_incapacitated()
            })
        });
        let tunnel = hero_worker || party_has_worker;
        if tunnel {
            movement.can_move_diagonally = false;
        }
        CreatureAgent {
            movement,
            enemy_owners,
            party_follower: creature.party_id.is_some() && !creature.is_leader,
            tunnel,
        }
    }

    /// StealGold.findGoldTile and KillCreatures.findPrey ask for a path
    /// that all active party members can take, including access to liquids.
    pub(super) fn hero_party_objective_agent(&self, kwd: &KwdFile, hero: &WorldCreature) -> CreatureAgent {
        let Some(party) = hero.party_id else {
            let mut agent = self.walking_agent(kwd, hero);
            // KillCreatures and StealGold use an ordinary creature, not the
            // KillPlayer tunneller. CreatureController always allows diagonals.
            agent.movement.can_move_diagonally = hero.movement.can_move_diagonally;
            return agent;
        };
        let mut agent = self.creature_agent(kwd, hero);
        for member in self.creatures.iter().filter(|c| {
            c.party_id == Some(party) && !c.is_incapacitated()
        }) {
            // Java asks the member controller, not just its Mobile flags:
            // a creature already on water/lava can get back out of it.
            let movement = self.movement_at_creature(kwd, member);
            agent.movement.can_fly &= movement.can_fly;
            agent.movement.can_walk_on_water &= movement.can_walk_on_water;
            agent.movement.can_walk_on_lava &= movement.can_walk_on_lava;
        }
        agent
    }

    /// `CreatureFallSystem.processTick`: гравитация, приземление и
    /// `FALLEN`/`GETTING_UP`. `LevelSimulation` вызывает её в фазе руления;
    /// скорость падения задана в юнитах в секунду, поэтому частота не важна.
    pub fn tick_creature_fall(&mut self, kwd: &KwdFile, tpf: f32) {
        for index in 0..self.creatures.len() {
            let creature = &mut self.creatures[index];
            if creature.removed {
                // Удалённое существо не падает.
                creature.falling = false;
                creature.fall = None;
                creature.fall_recovery = None;
                continue;
            }
            // `Leave.executeTask` выставляет только `falling` — это
            // `CreatureFall(PORTAL_DROP)`. Существо уже стоит на полу
            // портала, поэтому падает с `FLOOR_HEIGHT` до `UNDERFLOOR_HEIGHT`.
            if creature.falling && creature.fall.is_none() && creature.fall_recovery.is_none() {
                creature.fall = Some(CreatureFall {
                    fall_type: FallType::PortalDrop,
                    height: FLOOR_HEIGHT,
                });
            }
        }

        // `Math.max(y - tpf * GRAVITY, floorHeight)`.
        let mut landed = Vec::new();
        for index in 0..self.creatures.len() {
            let Some(fall) = self.creatures[index].fall else { continue };
            let floor = match fall.fall_type {
                FallType::PortalDrop => super::UNDERFLOOR_HEIGHT,
                FallType::Dropped | FallType::Conjured => FLOOR_HEIGHT,
            };
            let height = (fall.height - tpf * FALL_GRAVITY).max(floor);
            if height == floor {
                self.creatures[index].fall = None;
                landed.push((WorldCreatureId(index), fall.fall_type));
            } else {
                self.creatures[index].fall = Some(CreatureFall { height, ..fall });
            }
        }

        for &(id, fall_type) in &landed {
            // `CreatureFallSystem.processTick`: `CREATURE_LAND` на касании
            // пола, до ухода через портал и смены состояния.
            let floor = if fall_type == FallType::PortalDrop {
                super::UNDERFLOOR_HEIGHT
            } else {
                FLOOR_HEIGHT
            };
            let (creature_id, position) = {
                let creature = &self.creatures[id.0];
                (creature.creature_id, creature.pose.position)
            };
            let mut event = GameEvent::new(GameEventType::CreatureLand).about_creature(
                id,
                creature_id,
                position,
            );
            event.position = Some([position[0], floor, position[1]]);
            self.emit_game_event(event);

            if fall_type == FallType::PortalDrop {
                // Провалился сквозь пол портала — уходит из подземелья.
                self.leave_dungeon(kwd, id);
            } else {
                self.land_creature(kwd, id, fall_type);
            }
        }

        // FALLEN / GETTING_UP. Пока идёт отсчёт, `falling` не пускает ИИ:
        // так потерянное время совпадает с ожиданием анимаций.
        // Приземлившимся в этом же такте отсчёт не тратим: `FALLEN`
        // начинается в момент касания пола (`CreatureAi` пишется при
        // смене состояния), а не на `tpf` раньше.
        for index in 0..self.creatures.len() {
            if landed.iter().any(|&(landed_id, _)| landed_id.0 == index) {
                continue;
            }
            let Some(remaining) = self.creatures[index].fall_recovery else {
                continue;
            };
            let left = remaining - tpf;
            if left <= 0.0 {
                let creature = &mut self.creatures[index];
                creature.fall_recovery = None;
                creature.falling = false;
                // `GETTING_UP.update` — `changeState(IDLE)`: в рулении нет
                // rng для `IDLE.enter`, вход выполнит такт ИИ по флагу.
                creature.landed_pending_idle = true;
            } else {
                self.creatures[index].fall_recovery = Some(left);
            }
        }
    }

    /// Длительность `FALLEN` + `GETTING_UP` (`isStateTimeExceeded`):
    /// FALLEN держится `max(stunDuration, FALLBACK)`, затем GETTING_UP —
    /// длину анимации GET_UP. Общая для приземления и `knockDown`.
    fn fall_recovery_seconds(&self, kwd: &KwdFile, index: usize) -> f32 {
        let stun = self.creatures[index].stun_duration;
        let fallback = self.fall_animation_seconds(kwd, index, animation_type::FALLBACK);
        let get_up = self.fall_animation_seconds(kwd, index, animation_type::GET_UP);
        stun.max(fallback) + get_up
    }

    /// Приземление (`CreatureFallSystem`): `DROPPED` со `stunDuration` > 0 —
    /// `FALLEN`, иначе сразу `IDLE`; `CONJURED` — `IDLE`.
    fn land_creature(&mut self, kwd: &KwdFile, id: WorldCreatureId, fall_type: FallType) {
        let index = id.0;
        let stun = self.creatures[index].stun_duration;
        if fall_type == FallType::Dropped && stun > 0.0 {
            self.creatures[index].fall_recovery = Some(self.fall_recovery_seconds(kwd, index));
            // `updateDazedEffect`: звёзды над головой оглушённого при
            // приземлении (эффект 101), один раз на приземление.
            let position = self.creatures[index].pose.position;
            self.emit_generated_effect(
                101,
                [position[0], FLOOR_HEIGHT, position[1]],
                0.0,
            );
            return;
        }
        let creature = &mut self.creatures[index];
        creature.falling = false;
        // `CreatureFallSystem`: `changeState(IDLE)` — отложено до такта
        // ИИ (см. `landed_pending_idle`).
        creature.landed_pending_idle = true;
    }

    /// Порт `CreatureController.knockDown`: сбить с ног в `FALLEN` до
    /// подъёма (`GETTING_UP`); повторный удар перезапускает оглушение.
    /// Без `CreatureAi` (в руке, падает, вселён) и недееспособных — no-op:
    /// `isIncapacitated` (без здоровья/сознания, в воздухе `CreatureFall`,
    /// в руке `InHand`) и `CreatureRecuperating` — спящего в логове не
    /// сбивают. `falling`-флаг Java-компонента не заменяет: лежащее
    /// существо (`fall_recovery`) сбивается повторно, как в оригинале.
    pub(super) fn knock_down(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        let index = id.0;
        {
            let creature = &self.creatures[index];
            if creature.removed
                || creature.possessed_movement.is_some()
                || creature.fall.is_some()
                || creature.hand_carried
                || creature.health.is_none()
                || creature.condition != CreatureCondition::Mobile
                || creature.recuperating.is_some()
                || creature.ai_state == Some(AiState::Sleeping)
            {
                return;
            }
        }
        self.creatures[index].exit_state();
        self.creatures[index].clear_tasks();
        self.gold_work.remove(&id);
        let recovery = self.fall_recovery_seconds(kwd, index);
        let creature = &mut self.creatures[index];
        creature.stop_navigation();
        creature.fall_recovery = Some(recovery);
        creature.falling = true;
    }

    fn fall_animation_seconds(&self, kwd: &KwdFile, index: usize, animation: u8) -> f32 {
        kwd.creatures
            .as_ref()
            .and_then(|defs| defs.get(&self.creatures[index].creature_id))
            .map_or(0.0, |def| super::hunger::animation_seconds(def, animation) as f32)
    }

    /// `CreaturesController.leaveDungeon`: существо проваливается через портал
    /// и удаляется из мира. Золото оно уносит с собой, труп не остаётся.
    fn leave_dungeon(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        // `CreaturesController.leaveDungeon`: `CREATURE_LEFT` своему
        // хранителю. Вызванного Рогатого жнеца удаляют через
        // `CreaturesController.createController(...).remove()`, без события.
        let (owner_id, creature_id, summoned_reaper) = {
            let creature = &self.creatures[id.0];
            (
                creature.owner_id,
                creature.creature_id,
                creature.summoned_reaper.is_some(),
            )
        };
        if !summoned_reaper {
            let mut event = GameEvent::new(GameEventType::CreatureLeft);
            event.subject_kind = Some(super::ThingFlag::Creature);
            event.subject_id = i32::from(creature_id);
            self.emit_game_event(event.to_player(owner_id));
            // `CreaturesController.leaveDungeon`: порталы хранителя
            // некоторое время избегают типа ушедшего существа.
            self.creature_spawn.penalty.insert(
                (owner_id, creature_id),
                super::creature_spawn::PENALTY_GENERATIONS,
            );
        }
        self.release_creature_possession(id);
        self.remove_lair(id);
        let position = {
            let creature = &mut self.creatures[id.0];
            creature.clear_tasks();
            creature.exit_state();
            creature.gold = 0;
            creature.hand_carried = false;
            creature.falling = false;
            creature.fall = None;
            creature.fall_recovery = None;
            creature.condition = CreatureCondition::Dead;
            creature.dead_body_since = None;
            creature.health = None;
            creature.mood = None;
            creature.mana_generation = 0;
            creature.ai_state = None;
            creature.stop_navigation();
            creature.removed = true;
            position_tile(creature.pose.position)
        };
        // `EntityController.removeEntity`: перерисовать тайл и пересчитать
        // достижимость без существа.
        if let Some((x, z)) = position {
            self.mark_dirty(kwd, x, z);
        }
        self.invalidate_reachability();
    }

    /// Цикл руления: отдельный от логики/ИИ и от частоты кадров рендера.
    /// `CreatureFallSystem` тикает отдельно (`tick_creature_fall`).
    ///
    /// После шага руления — порт `PositionSystem.processChangedEntities`:
    /// смена тайла на блокирующую дверь (`Navigation` + `Owner` есть)
    /// откатывает существо в центр предыдущего тайла и снимает маршрут
    /// (`push_back_from_blocking_door`). Предыдущий тайл — `last_tile`
    /// прошлого такта, как `mapTilesByEntities` у оригинала.
    pub fn tick_creature_steering(&mut self, kwd: &KwdFile, tpf: f32) {
        for index in 0..self.creatures.len() {
            let (hand_carried, falling, possessed, has_navigation, owner_id, previous_tile) = {
                let creature = &self.creatures[index];
                (
                    creature.hand_carried,
                    creature.falling,
                    creature.possessed_movement.is_some(),
                    creature.navigation.is_some(),
                    creature.owner_id,
                    creature.last_tile,
                )
            };
            // Существо в руке или в воздухе не рулит: позицией управляют
            // рука хранителя и `CreatureFallSystem`.
            if hand_carried || falling {
                let creature = &mut self.creatures[index];
                creature.steering = None;
                creature.last_tile = position_tile(creature.pose.position);
                continue;
            }
            // `MovementSystem` не рулит вселёнными существами: их движением
            // занимается `PossessedMovementSystem` (N1).
            if possessed {
                let creature = &mut self.creatures[index];
                creature.steering = None;
                creature.last_tile = position_tile(creature.pose.position);
                continue;
            }
            if !has_navigation {
                let creature = &mut self.creatures[index];
                creature.steering = None;
                creature.last_tile = position_tile(creature.pose.position);
                continue;
            }
            // Руление и откат из двери — двумя заимствованиями: помощник
            // откатывает по `&World`, а поза/маршрут живут в существе.
            let still_navigating = {
                let creature = &mut self.creatures[index];
                let route = creature.navigation.as_ref().expect("navigation checked");
                // MovementSystem пересоздаёт руление только при смене тайла цели.
                if creature
                    .steering
                    .as_ref()
                    .is_none_or(|s| s.target() != route.target)
                {
                    creature.steering = Steering::new(route, creature.effective_speed());
                }
                // Скорость Java считает по позиции агента, а не по `Position`.
                let agent_position = creature
                    .steering
                    .as_ref()
                    .and_then(Steering::agent_position)
                    .unwrap_or(creature.pose.position);
                let ground = position_tile(agent_position)
                    .filter(|&(x, z)| x < self.width && z < self.height)
                    .and_then(|(x, z)| {
                        self.tiles
                            .get(usize::from(z) * usize::from(self.width) + usize::from(x))
                    })
                    .map_or(Ground::Land, |tile| {
                        if Self::has_flag(kwd, tile.terrain_id, terrain_flag::WATER) {
                            Ground::Water
                        } else if Self::has_flag(kwd, tile.terrain_id, terrain_flag::LAVA) {
                            Ground::Lava
                        } else {
                            Ground::Land
                        }
                    });
                let speed = max_speed(
                    creature.effective_speed(),
                    creature.health,
                    creature.worker,
                    creature.movement.can_fly,
                    ground,
                );
                let stepped = creature
                    .steering
                    .as_mut()
                    .is_some_and(|s| s.step(&mut creature.pose, speed, tpf));
                if !stepped {
                    creature.navigation = None;
                    creature.steering = None;
                }
                stepped
            };
            if still_navigating {
                let (mut pose, mut navigation) = {
                    let creature = &mut self.creatures[index];
                    (creature.pose, creature.navigation.take())
                };
                let pushed_back = push_back_from_blocking_door(
                    self,
                    owner_id,
                    &mut pose,
                    &mut navigation,
                    previous_tile,
                );
                let creature = &mut self.creatures[index];
                creature.pose = pose;
                creature.navigation = navigation;
                if pushed_back {
                    creature.steering = None;
                }
            }
            let creature = &mut self.creatures[index];
            creature.last_tile = position_tile(creature.pose.position);
        }
    }

    /// `CreatureController.getResearchPerTick`: на первом такте каждой
    /// секунды шлёпнутое существо получает
    /// `ticksPerSec² * процент * points / 100` (C8).
    pub fn research_per_tick_for(&self, kwd: &KwdFile, id: WorldCreatureId, time: f64) -> i32 {
        let creature = &self.creatures[id.0];
        let points = creature.research_per_tick;
        if creature.slap_started_at.is_none() {
            return points;
        }
        let ticks_per_sec = i32::from(self.logic_ticks_per_second());
        // `Math.round(gameTimer.getGameTime() * ticksPerSecond)`; время
        // положительное, поэтому `f64::round` совпадает с `Math.round`.
        if (time * f64::from(ticks_per_sec)).round() as i64 % i64::from(ticks_per_sec) != 0 {
            return points;
        }
        // Java приводит значение настройки к int и считает в int.
        let bonus_percentage =
            misc_value(kwd, MiscType::IncreasedWorkRatePecentageFromSlapping) as i32;
        points.wrapping_add(
            ticks_per_sec
                .wrapping_mul(ticks_per_sec)
                .wrapping_mul(bonus_percentage)
                .wrapping_mul(points)
                / 100,
        )
    }

    /// `CreatureAttraction.isSatisfied`: комнаты заданного типа суммарно не
    /// меньше `roomSize` тайлов, золота и маны не меньше заданного. Тип
    /// `CREATURE` в оригинале не останавливает выбор, `ROOM` без размера
    /// (0) всегда удовлетворён.
    pub fn creature_attraction_satisfied(&self, creature: &Creature, player_id: u8) -> bool {
        for attraction in creature.attractions.iter() {
            match attraction.r#type {
                AttractionType::Room => {
                    let room_id = attraction.room_id.unwrap_or(0);
                    let required = usize::from(attraction.room_size.unwrap_or(0));
                    let tiles: usize = self
                        .rooms
                        .iter()
                        .filter(|room| {
                            !room.destroyed && room.room_id == room_id && room.owner_id == player_id
                        })
                        .map(|room| room.coordinates.len())
                        .sum();
                    if tiles < required {
                        return false;
                    }
                }
                AttractionType::Gold => {
                    let Some(amount) = attraction.amount else { continue };
                    if self.keeper(player_id).map_or(0, |keeper| keeper.gold())
                        < i32::from(amount)
                    {
                        return false;
                    }
                }
                AttractionType::Mana => {
                    let Some(amount) = attraction.amount else { continue };
                    if self.keeper(player_id).map_or(0, |keeper| keeper.mana())
                        < i32::from(amount)
                    {
                        return false;
                    }
                }
                // `CREATURE`: сравнение с нулём никогда не мешает; `None`/неизвестный.
                AttractionType::Creature | AttractionType::None | AttractionType::Unknown(_) => {}
            }
        }
        true
    }

    /// Создать компонент `SummonedReaper` (вызов Рогатого жнеца). Заклинание
    /// вызова в Rust ещё не перенесено, поэтому компонент ставится напрямую.
    pub fn summon_reaper(
        &mut self,
        id: WorldCreatureId,
        summon_time: f64,
        lifetime: f64,
        mana_drain: i32,
    ) -> bool {
        let Some(creature) = self.creatures.get_mut(id.0) else {
            return false;
        };
        creature.summoned_reaper = Some(SummonedReaper::new(summon_time, lifetime, mana_drain));
        true
    }

    /// `SummonedReaper` существа, если оно вызвано.
    pub fn summoned_reaper(&self, id: WorldCreatureId) -> Option<SummonedReaper> {
        self.creatures.get(id.0)?.summoned_reaper
    }

    /// `SummonedReaperSystem.processTick` (C17): бесплатные 50 секунд, затем
    /// ежесекундная проверка маны через `startReaperMana`/`endReaperMana`,
    /// уход по шлепку/сроку/нехватке маны и удаление через 6 секунд.
    pub(super) fn tick_summoned_reapers(&mut self, kwd: &KwdFile, time: f64) {
        for index in 0..self.creatures.len() {
            let id = WorldCreatureId(index);
            let Some(reaper) = self.creatures[index].summoned_reaper else {
                continue;
            };
            if self.creatures[index].removed {
                continue;
            }
            if self.is_gem_fetcher(id) {
                self.tick_gem_fetch(kwd, id, time);
                continue;
            }
            if let Some(leave_time) = reaper.leave_time {
                if time >= leave_time + REAPER_LEAVE_DURATION_SECONDS {
                    // `creaturesController.createController(entityId).remove()`.
                    self.leave_dungeon(kwd, id);
                }
                continue;
            }
            if self.reaper_is_dismissed(id, reaper, time) {
                self.leave_reaper(id, time);
                continue;
            }
            // `SummonedReaperSystem`: решение — только с `CreatureAi`
            // (на ногах, не в полёте/руке); без цели для боя и Сердца
            // (`ReaperAi.think == false`) Жнец уходит.
            let has_ai = {
                let creature = &self.creatures[index];
                creature.ai_state.is_some()
                    && !creature.falling
                    && creature.fall.is_none()
                    && !creature.hand_carried
            };
            if has_ai && !self.reaper_think(kwd, id, time) {
                self.leave_reaper(id, time);
            }
        }
    }

    /// Порт `ReaperAi.think`: занят — ничего не решает; иначе в одном
    /// случае из трёх бродит, иначе идёт к ближайшему достижимому врагу,
    /// иначе — к ближайшему вражескому Сердцу; некуда — `false` (уход).
    fn reaper_think(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) -> bool {
        let owner_id = self.creatures[id.0].owner_id;
        // Хранителя нет — в Java `think` сразу `true` (остаётся).
        if self.keeper(owner_id).is_none() {
            return true;
        }
        if self.reaper_is_busy(id) {
            return true;
        }

        // У такта нет общего rng: локальный, засеян номером такта и
        // индексом существа (Java — `new Random()` на систему).
        let mut rng = crate::navigation::JavaRandom::new(
            (self.logic_tick as i64) ^ ((id.0 as i64 + 1).wrapping_mul(31)),
        );
        if rng.next_int(3) == 0 {
            self.wander(kwd, id, time, &mut rng);
            return true;
        }

        if let Some(target) = self.reaper_nearest_enemy(kwd, id) {
            let creature = &mut self.creatures[id.0];
            creature.attack_target = Some(target);
            creature.heart_attack_target = None;
            // Как `hero_kill_creatures`: прямая установка `FIGHT`;
            // `change_state` здесь не вызывается (нет def для входа).
            creature.ai_state = Some(AiState::Fight);
            return true;
        }

        self.reaper_go_to_enemy_heart(kwd, id, time, &mut rng)
    }

    /// `ReaperAi.isBusy`. В порте нет состояния `WANDER` (брожение живёт
    /// внутри `IDLE` с навигацией), поэтому `IDLE` в пути — занят, как
    /// Java `WANDER` до остановки.
    fn reaper_is_busy(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        match creature.ai_state {
            None => true,
            Some(AiState::Idle) => {
                creature.navigation().is_some() && !creature.stopped_or_at_walk_end()
            }
            Some(
                AiState::Work
                | AiState::Follow
                | AiState::Flee
                | AiState::Sleeping
                | AiState::HeroRecuperating
                | AiState::Eating,
            ) => false,
            Some(AiState::Fight) => creature
                .attack_target
                .is_some_and(|target| self.reaper_is_enemy_to_attack(id, target)),
            Some(_) => true,
        }
    }

    /// `ReaperAi.isEnemyToAttack`: живой, на ногах, не выведенный из боя.
    fn reaper_is_enemy_to_attack(&self, reaper_id: WorldCreatureId, candidate: WorldCreatureId) -> bool {
        if candidate == reaper_id {
            return false;
        }
        let Some(creature) = self.creatures.get(candidate.0) else {
            return false;
        };
        let owner_id = self.creatures[reaper_id.0].owner_id;
        let enemy = self
            .keeper(owner_id)
            .is_some_and(|keeper| keeper.is_enemy(i16::from(creature.owner_id)));
        enemy
            && !creature.removed
            && creature.health.is_some_and(|health| health.current > 0)
            && creature.condition == CreatureCondition::Mobile
            && !creature.hand_carried
            && !creature.imprisoned
            && !creature.tortured
            && creature.tortured_info.is_none()
            && position_tile(creature.pose.position).is_some()
            && !creature
                .summoned_reaper
                .is_some_and(|reaper| reaper.is_leaving())
    }

    /// `ReaperAi.findNearestEnemy`: ближайший по квадрату расстояния
    /// достижимый враг (сортировка кандидатов до проверки пути).
    fn reaper_nearest_enemy(&self, kwd: &KwdFile, id: WorldCreatureId) -> Option<WorldCreatureId> {
        let position = self.creatures[id.0].pose.position;
        let mut enemies: Vec<WorldCreatureId> = self
            .creatures
            .iter()
            .enumerate()
            .map(|(index, _)| WorldCreatureId(index))
            .filter(|&candidate| self.reaper_is_enemy_to_attack(id, candidate))
            .collect();
        enemies.sort_by(|&a, &b| {
            distance_squared(self.creatures[a.0].pose.position, position)
                .total_cmp(&distance_squared(self.creatures[b.0].pose.position, position))
        });
        let from = position_tile(position)?;
        let creature = &self.creatures[id.0];
        let pathfinder = PathFinder::new(self, kwd, self.creature_agent(kwd, creature));
        enemies.iter().copied().find(|&candidate| {
            position_tile(self.creatures[candidate.0].pose.position)
                .is_some_and(|to| pathfinder.is_reachable(from, to))
        })
    }

    /// `ReaperAi.goToNearestEnemyHeart`: Сердца врагов сортируются по
    /// `dx*dx + 2*dy` без знака; ход — к Сердцу, иначе к случайному
    /// доступному тайлу в радиусе 2 от него. На Сердце — оставаться.
    fn reaper_go_to_enemy_heart(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        time: f64,
        rng: &mut crate::navigation::JavaRandom,
    ) -> bool {
        let owner_id = self.creatures[id.0].owner_id;
        let Some(from) = position_tile(self.creatures[id.0].pose.position) else {
            return false;
        };
        let mut hearts: Vec<Point> = Vec::new();
        for (_, object) in self.objects() {
            if object.object_id != super::OBJECT_HEART_ID
                || !object.health.is_some_and(|health| health.current > 0)
            {
                continue;
            }
            let enemy = self
                .keeper(owner_id)
                .is_some_and(|keeper| keeper.is_enemy(i16::from(object.owner_id)));
            let destroyed = self
                .keeper(object.owner_id)
                .is_some_and(|keeper| keeper.is_destroyed());
            if !enemy || destroyed {
                continue;
            }
            if let Some(tile) = position_tile([object.position[0], object.position[2]]) {
                hearts.push(tile);
            }
        }
        // `heartDistance` сравнивается беззнаково (`compareUnsigned`),
        // поэтому Сердце с меньшим y может считаться дальним.
        hearts.sort_by_key(|&heart| {
            let dx = i32::from(heart.0) - i32::from(from.0);
            let dy = i32::from(heart.1) - i32::from(from.1);
            (dx * dx + 2 * dy) as u32
        });

        for heart in hearts {
            if from == heart {
                return true;
            }
            let order = self.navigate_creature_to_work(
                kwd,
                id,
                [f32::from(heart.0), f32::from(heart.1)],
                None,
                None,
                time,
            );
            if matches!(order, CreatureOrder::Moving | CreatureOrder::AtWorkPosition) {
                // Java ставит `WANDER`+`Navigation` на Сердце; в порте
                // ход живёт в `IDLE` (занятость — по навигации).
                self.creatures[id.0].ai_state = Some(AiState::Idle);
                return true;
            }
            let destination = {
                let agent = self.creature_agent(kwd, &self.creatures[id.0]);
                PathFinder::new(self, kwd, agent).find_random_accessible_tile(heart, 2, rng)
            };
            if let Some(destination) = destination {
                let order = self.navigate_creature_to_work(
                    kwd,
                    id,
                    [f32::from(destination.0), f32::from(destination.1)],
                    None,
                    None,
                    time,
                );
                if matches!(order, CreatureOrder::Moving | CreatureOrder::AtWorkPosition) {
                    self.creatures[id.0].ai_state = Some(AiState::Idle);
                    return true;
                }
            }
        }
        false
    }

    /// `SummonedReaperSystem.isDismissed`.
    fn reaper_is_dismissed(
        &mut self,
        id: WorldCreatureId,
        reaper: SummonedReaper,
        time: f64,
    ) -> bool {
        // «Шлепок отправляет его обратно».
        if self.creatures[id.0]
            .slap_started_at
            .is_some_and(|slap| slap >= reaper.summon_time)
        {
            return true;
        }
        if reaper.lifetime > 0.0 {
            return time >= reaper.summon_time + reaper.lifetime;
        }
        if reaper.mana_drain > 0 && time >= reaper.summon_time + REAPER_UPKEEP_DELAY_SECONDS {
            return !self.reaper_pay_upkeep(id, reaper, time);
        }
        false
    }

    /// `SummonedReaperSystem.payUpkeep`: первый платный такт только включает
    /// дренаж, дальше раз в секунду проверяется, что маны хватает.
    fn reaper_pay_upkeep(
        &mut self,
        id: WorldCreatureId,
        reaper: SummonedReaper,
        time: f64,
    ) -> bool {
        let Some(check_time) = reaper.mana_check_time else {
            self.start_reaper_mana(id, reaper.mana_drain);
            self.set_reaper_mana_check(id, time);
            return true;
        };
        if time - check_time < REAPER_MANA_CHECK_INTERVAL_SECONDS {
            return true;
        }
        let owner_id = self.creatures[id.0].owner_id;
        if self
            .keeper(owner_id)
            .is_none_or(|keeper| keeper.mana() < reaper.mana_drain)
        {
            return false;
        }
        self.set_reaper_mana_check(id, time);
        true
    }

    fn set_reaper_mana_check(&mut self, id: WorldCreatureId, time: f64) {
        if let Some(reaper) = self.creatures[id.0].summoned_reaper.as_mut() {
            reaper.mana_check_time = Some(time);
        }
    }

    /// `SummonedReaperSystem.leave`: снять дренаж, задачу и навигацию; через
    /// `LEAVE_DURATION_SECONDS` `tick_summoned_reapers` удалит существо.
    fn leave_reaper(&mut self, id: WorldCreatureId, time: f64) {
        if self.creatures[id.0]
            .summoned_reaper
            .is_some_and(|reaper| reaper.is_paying())
        {
            self.end_reaper_mana(id);
        }
        let creature = &mut self.creatures[id.0];
        creature.clear_tasks();
        creature.ai_state = None;
        creature.stop_navigation();
        if let Some(reaper) = creature.summoned_reaper.as_mut() {
            reaper.leave_time = Some(time);
            reaper.mana_check_time = None;
        }
    }
}

#[cfg(test)]
impl World {
    /// Синтетическое существо для тестов правил руки: без каталога и `things`.
    pub(crate) fn push_test_creature(
        &mut self,
        position: [f32; 2],
        owner_id: u8,
        worker: bool,
        can_be_picked_up: bool,
    ) -> WorldCreatureId {
        let id = WorldCreatureId(self.creatures.len());
        // A synthetic fixture is not an in-game spawn.
        self.creatures.push(WorldCreature {
            creature_id: 1,
            name: format!("Test creature {}", id.0),
            blood_type: BLOOD_TYPES[0].into(),
            owner_id,
            control_id: owner_id,
            imprisoned: false,
            tortured: false,
            can_be_slapped: true,
            immune_to_turncoat: false,
            turncoat: None,
            frozen: None,
            poisoned: None,
            armour: None,
            invulnerable: None,
            invisible: None,
            on_fire: None,
            chicken_end: None,
            summoned_reaper: None,
            portal_attracted: false,
            level: 1,
            height: 1.0,
            experience: 0,
            experience_to_next_level: 0,
            experience_per_second: 0,
            experience_per_tick_training: 0,
            experience_work_time: None,
            training_task: false,
            training_started: false,
            combat_pit_room: None,
            trigger_id: None,
            condition: CreatureCondition::Mobile,
            dead_body_since: None,
            removed: false,
            health: Some(Health {
                current: 100,
                maximum: 100,
            }),
            gold: 0,
            max_gold: 0,
            efficiency: 100,
            hand_carried: false,
            slap_started_at: None,
            slap_work_bonus: false,
            slap_speed_until: None,
            slap_damage: 0,
            anger_slap: 0,
            time_sleep: 0,
            worker,
            can_be_picked_up,
            peaceful: false,
            research_per_tick: 0,
            mana_gen_prayer: 0,
            mana_generation: 0,
            call_to_arms: None,
            follow_target: None,
            manufacture_per_tick: 0,
            decompose_value: 0,
            torture_time_to_convert: 0.0,
            possession_mana_cost: 0,
            party_id: None,
            is_leader: false,
            hero_party_id: 0,
            hero_party_member_index: 0,
            hero_follower: false,
            hero_objective_kind: 0,
            hero_objective_target: 0,
            hero_objective_action_point_id: 0,
            hero_objective_player_id: 0,
            waypoint_destination: None,
            waypoint_step: None,
            hero_march: None,
            gold_theft: None,
            player_objective: None,
            return_to_hero_lair: false,
            tool: false,
            possessed_movement: None,
            pose: Pose {
                position,
                rotation: 0.0,
            },
            base_speed: 1.0,
            movement: Navigable {
                owner_id,
                can_move_diagonally: true,
                can_fly: false,
                can_walk_on_water: false,
                can_walk_on_lava: false,
                can_break_doors: false,
            },
            fighter: false,
            navigation: None,
            retry: None,
            steering: None,
            last_tile: position_tile(position),
            research_work: None,
            train_work: None,
            manufacture_work: None,
            battle_member: None,
            hauled_by: None,
            casino_big_winner: None,
            gamble_work: None,
            collect_work: None,
            tortured_info: None,
            imprisoned_health_check: None,
            torture_work: None,
            pray_work: None,
            guard_work: None,
            ai_dropped_at: None,
            ai_was_falling: false,
            ai_mood_seen: 0,
            pending_sacrifice: false,
            no_prisoner_mask: 0,
            research_job_picked_at: None,
            ai_state: None,
            recorded_state: None,
            state_started_at: 0.0,
            hunger: None,
            hunger_fill: 0,
            eat_work: None,
            sleep: None,
            lair_work: None,
            pay: 0,
            creature_pay: None,
            pay_work: None,
            motionless: 0.0,
            dig_work: None,
            haul_work: None,
            worker_motionless: None,
            worker_lost_task: false,
            damage: None,
            recuperating: None,
            own_land_health_increase: 0,
            dies_instantly: false,
            mood: None,
            mood_work: None,
            mood_job: (f64::NEG_INFINITY, f64::NEG_INFINITY),
            falling: false,
            fall: None,
            fall_recovery: None,
            landed_pending_idle: false,
            lair_rest_on_landing: false,
            stun_duration: 0.0,
            kill_player: None,
            senses: None,
            threat: 0,
            fear: 0,
            fearless: false,
            run_speed: 0.0,
            melee: super::combat::MeleeAttack {
                damage: 0,
                recharge: 0.0,
                range: 0.0,
                started_at: None,
                swipe: false,
            },
            melee_hit: None,
            unconscious_since: None,
            attack_target: None,
            heart_attack_target: None,
            attack_door: None,
            back_off: None,
            spellbook: Vec::new(),
            cast_pending: None,
        });
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::RoomInstance;
    use ok_assets::kwd::creatures::Attraction;
    use ok_assets::kwd::terrain::terrain_flag;
    use ok_assets::kwd::variables::MiscVariable;
    use ok_assets::kwd::{BridgeTerrainType, GameMap, Tile};

    const OWNER: u8 = 3;
    const WIDTH: u16 = 8;
    const HEIGHT: u16 = 6;
    const STEERING_TICK: f32 = 1.0 / 60.0;

    #[test]
    fn ordinary_creature_identity_draws_twice_from_shared_utils_random() {
        let (mut kwd, mut world) = fixture();
        let creature_id = 1;
        kwd.creatures = Some([(creature_id, Creature { creature_id, ..Creature::default() })].into());
        world.set_utils_random_seed(73);
        let mut java = crate::navigation::JavaRandom::new(73);
        for _ in 0..2 {
            let id = world.spawn_creature(&kwd, creature_id, 3, [2.0, 2.0], 1, SpawnKind::Place).unwrap();
            let creature = world.creature(id).unwrap();
            let name = CREATURE_NAMES[java.next_int(CREATURE_NAMES.len() as u32) as usize];
            let blood = BLOOD_TYPES[java.next_int(BLOOD_TYPES.len() as u32) as usize];
            assert_eq!((creature.name(), creature.blood_type()), (name, blood));
        }
        assert_eq!(world.utils_random.next_int(100), java.next_int(100));
    }

    fn fixture() -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(ok_assets::kwd::LevelInfo {
                ticks_per_sec: 30,
                ..ok_assets::kwd::LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|_| {
                        (0..WIDTH).map(|_| Tile {
                            terrain_id: 1,
                            player_id: OWNER,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    1,
                    ok_assets::kwd::terrain::Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..ok_assets::kwd::terrain::Terrain::default()
                    },
                )]
                .into(),
            ),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    #[test]
    fn preplaced_instantly_dying_hero_expires_on_dead_body_deadline() {
        use ok_assets::kwd::things::GoodCreature;

        let (mut kwd, _) = fixture();
        kwd.creatures = Some([(
            1,
            Creature {
                creature_id: 1,
                attributes: ok_assets::kwd::creatures::CreatureAttributes {
                    hp: 100,
                    ..Default::default()
                },
                ..Default::default()
            },
        )].into());
        kwd.things = Some(vec![Thing::GoodCreature(GoodCreature {
            base: CreatureThing {
                creature_id: 1,
                pos_x: 2,
                pos_y: 2,
                level: 1,
                initial_health: 100,
                flags: thing_creature_flag::START_AS_DYING,
                ..Default::default()
            },
            flags2: thing_creature_flag2::DIES_INSTANTLY,
            ..Default::default()
        })]);
        let decay = ok_assets::kwd::variables::MiscType::DeadBodyDiesAfterSeconds.value();
        kwd.vars.variables.insert(decay, MiscVariable {
            variable_id: decay,
            value: 4.0,
            ..Default::default()
        });

        let mut world = World::new(&kwd, &[OWNER, GOOD_PLAYER_ID as u8]).unwrap();
        let body = WorldCreatureId(0);
        assert_eq!(world.creatures[body.0].condition, CreatureCondition::Dead);
        assert_eq!(world.creatures[body.0].dead_body_since, Some(0.0));
        world.game_time = 3.75;
        world.tick_death(&kwd, 0.25);
        assert!(!world.creatures[body.0].removed);
        world.game_time = 4.0;
        world.tick_death(&kwd, 0.25);
        assert!(world.creatures[body.0].removed);
    }

    #[test]
    fn placed_creature_gold_uses_unclamped_java_double_truncation() {
        use ok_assets::kwd::things::KeeperCreature;

        let (mut kwd, _) = fixture();
        kwd.creatures = Some([(
            1,
            Creature {
                creature_id: 1,
                attributes: ok_assets::kwd::creatures::CreatureAttributes {
                    max_gold_held: 100,
                    ..Default::default()
                },
                ..Default::default()
            },
        )].into());
        let cases = [(0, 0), (29, 28), (58, 57), (125, 125)];
        kwd.things = Some(cases.iter().enumerate().map(|(index, &(percentage, _))| {
            Thing::KeeperCreature(KeeperCreature {
                player_id: OWNER,
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: index as i32 + 1,
                    pos_y: 2,
                    level: 1,
                    initial_health: 100,
                    gold_held: percentage,
                    ..Default::default()
                },
                ..Default::default()
            })
        }).collect());

        let world = World::new(&kwd, &[OWNER]).unwrap();
        assert_eq!(
            world.creatures().map(|(_, creature)| creature.gold).collect::<Vec<_>>(),
            cases.map(|(_, expected)| expected),
        );
    }

    #[test]
    fn hand_pickup_cancels_pending_strike_but_preserves_cooldown() {
        let (_kwd, mut world) = fixture();
        let attacker = world.push_test_creature([2.0, 2.0], OWNER, false, true);
        let target = world.push_test_creature([3.0, 2.0], OWNER, false, true);
        world.creatures[attacker.0].melee.started_at = Some(10.0);
        world.creatures[attacker.0].melee_hit =
            Some(crate::world::combat::MeleeHit::creature(target, 11.0));

        assert_eq!(world.take_hand_creature_by_id(OWNER, attacker), Some(attacker));
        assert!(world.creatures[attacker.0].melee_hit.is_none());
        assert!(world.drop_hand_creature_at_for_player(attacker, (2, 2), OWNER));
        assert_eq!(world.creatures[attacker.0].melee.started_at, Some(10.0));
    }

    /// C15: сброс из руки начинает `CreatureFall(DROPPED)` с высоты
    /// `DROP_HEIGHT`, а не телепортирует на пол.
    #[test]
    fn drop_from_hand_starts_falling() {
        let (_kwd, mut world) = fixture();
        let id = world.push_test_creature([2.0, 2.0], OWNER, false, true);
        assert_eq!(world.take_hand_creature_at((2, 2), OWNER), Some(id));

        assert!(world.drop_hand_creature_at_for_player(id, (2, 2), OWNER));

        let creature = world.creature(id).expect("creature");
        assert!(creature.is_falling());
        assert_eq!(
            creature.fall.map(|fall| fall.fall_type),
            Some(FallType::Dropped)
        );
        assert_eq!(creature.position()[1], DROP_HEIGHT);
        assert!(!creature.hand_carried());
    }

    #[test]
    fn hand_drop_preserves_java_pointed_coordinates() {
        // Same vertical rays as tile_picker.trace: Java returns two different
        // hit positions on (2,2). GameWorldController.dropCreature preserves
        // those coordinates in Position; only the drop height is substituted.
        for hit in [[2.25, 1.75], [1.75, 2.375]] {
            let (_kwd, mut world) = fixture();
            let id = world.push_test_creature([1.0, 1.0], OWNER, false, true);
            assert_eq!(world.take_hand_creature_at((1, 1), OWNER), Some(id));
            world.take_game_events();
            assert!(world.drop_hand_creature_at_position_for_player(id, (2, 2), hit, OWNER));
            assert_eq!(world.creature(id).unwrap().position(), [hit[0], DROP_HEIGHT, hit[1]]);
            let events = world.take_game_events();
            let event = events.iter().find(|e| e.event_type == GameEventType::Dropped).unwrap();
            let pos = event.position.unwrap();
            assert_eq!([pos[0], pos[2]], hit);
            assert_eq!(event.tile, Some((2, 2)));
        }
    }

    #[test]
    fn rejected_pointed_drop_preserves_hand_and_emits_nothing() {
        let (_kwd, mut world) = fixture();
        let id = world.push_test_creature([1.0, 1.0], OWNER, false, true);
        assert_eq!(world.take_hand_creature_at((1, 1), OWNER), Some(id));
        world.take_game_events();
        let before = world.creature(id).unwrap().position();
        assert!(!world.drop_hand_creature_at_position_for_player(id, (WIDTH, 2), [WIDTH as f32, 2.0], OWNER));
        let creature = world.creature(id).unwrap();
        assert!(creature.hand_carried());
        assert_eq!(creature.position(), before);
        assert!(world.take_game_events().is_empty());
    }

    /// U34: подъём и сброс существа публикуют `PICKED_UP`/`DROPPED`.
    #[test]
    fn hand_pickup_and_drop_emit_events() {
        use crate::world::GameEventEntity;

        let (_kwd, mut world) = fixture();
        let id = world.push_test_creature([2.0, 2.0], OWNER, false, true);
        world.take_game_events();

        assert_eq!(world.take_hand_creature_at((2, 2), OWNER), Some(id));
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::PickedUp);
        assert_eq!(
            events[0].entity,
            Some(GameEventEntity::Creature(id))
        );
        assert_eq!(events[0].subject_id, 1);
        assert_eq!(events[0].tile, Some((2, 2)));

        assert!(world.drop_hand_creature_at_for_player(id, (2, 2), OWNER));
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::Dropped);
        assert_eq!(
            events[0].entity,
            Some(GameEventEntity::Creature(id))
        );
        assert_eq!(events[0].tile, Some((2, 2)));
    }

    /// C15/N2: падение завершается приземлением, снимает `CreatureFall` и
    /// переводит существо в `IDLE` (по умолчанию `stunDuration` = 0).
    #[test]
    fn falling_creature_lands_and_clears_fall_flag() {
        let (kwd, mut world) = fixture();
        let id = world.push_test_creature([2.0, 2.0], OWNER, false, true);
        world.creatures[id.0].hand_carried = true;
        assert!(world.drop_hand_creature_at_for_player(id, (2, 2), OWNER));

        for _ in 0..600 {
            world.tick_creature_fall(&kwd, STEERING_TICK);
            if !world.creature(id).expect("creature").is_falling() {
                break;
            }
        }

        let creature = world.creature(id).expect("creature");
        assert!(!creature.is_falling());
        assert!(creature.fall.is_none());
        assert_eq!(creature.position()[1], FLOOR_HEIGHT);
        // `IDLE.enter` выполняет такт ИИ по `landed_pending_idle`
        // (в рулении нет rng для входа в состояние).
        assert!(creature.landed_pending_idle);
        assert_eq!(creature.ai_state(), None);
    }

    /// `putToKeeperHand`: подъём в руку снимает автомат, задачу, цель,
    /// бойца Ямы и плен/пытки; в руке ИИ не тикает.
    #[test]
    fn hand_pickup_strips_ai_state_and_tasks() {
        let (kwd, mut world) = fixture();
        let id = world.push_test_creature([2.0, 2.0], OWNER, false, true);
        let other = world.push_test_creature([3.0, 2.0], OWNER, false, true);
        {
            let creature = &mut world.creatures[id.0];
            creature.ai_state = Some(AiState::Work);
            creature.recorded_state = Some(AiState::Work);
            creature.research_work = Some(crate::world::research_work::test_research_work(true));
            creature.attack_target = Some(other);
            creature.combat_pit_room = Some(0);
            creature.imprisoned = true;
            creature.follow_target = Some(other);
        }

        assert_eq!(world.take_hand_creature_at((2, 2), OWNER), Some(id));

        let creature = world.creature(id).expect("creature");
        assert!(creature.hand_carried());
        assert_eq!(creature.ai_state(), None);
        assert!(creature.recorded_state.is_none());
        assert!(creature.research_work().is_none());
        assert_eq!(creature.attack_target, None);
        assert!(!creature.is_combat_pit_fighter());
        assert!(!creature.is_imprisoned());
        assert_eq!(creature.follow_target(), None);
        assert!(creature.navigation().is_none());

        // В руке такт ИИ полностью пропущен: состояние не появляется.
        let mut rng = crate::navigation::JavaRandom::new(0);
        world.tick_researcher(&kwd, id, 0.0, 1.0 / 30.0, &mut rng);
        assert_eq!(world.creature(id).expect("creature").ai_state(), None);
    }

    /// `EntityPickupValidator.isValidOwner`: существо поднимает его
    /// контролёр (`controlId`) — пленника берёт держатель, а не владелец;
    /// при подъёме плен/пытка снимаются (ветка `putToKeeperHand` выше).
    #[test]
    fn prisoner_is_picked_up_by_control_holder_only() {
        let (_kwd, mut world) = fixture();
        let enemy_owner = 4;
        let id = world.push_test_creature([2.0, 2.0], enemy_owner, false, true);
        {
            let creature = &mut world.creatures[id.0];
            creature.control_id = OWNER;
            creature.imprisoned = true;
            creature.tortured = true;
        }
        // Владелец больше не поднимает своего пленника.
        assert_eq!(world.take_hand_creature_by_id(enemy_owner, id), None);
        // Держатель поднимает по id; плен и пытка сняты.
        assert_eq!(world.take_hand_creature_by_id(OWNER, id), Some(id));
        let creature = world.creature(id).expect("creature");
        assert!(creature.hand_carried());
        assert!(!creature.is_imprisoned());
        assert!(!creature.is_tortured());
    }

    /// `GameWorldController.canPickUpEntity`: активный `Turncoat`
    /// не поднимается ни контролёром, ни стороной заклинания.
    #[test]
    fn turncoat_creature_cannot_be_picked_up() {
        let (_kwd, mut world) = fixture();
        let id = world.push_test_creature([2.0, 2.0], OWNER, false, true);
        world.creatures[id.0].turncoat = Some(Turncoat {
            player_id: 4,
            end_time: 100.0,
        });
        assert_eq!(world.take_hand_creature_at((2, 2), OWNER), None);
        assert_eq!(world.take_hand_creature_by_id(4, id), None);
        assert!(!world.creature(id).expect("creature").hand_carried());
    }

    /// `EntityPickupValidator.isValidOwner(..., tool)`: герой-`tool`
    /// поднимается любым хранителем, а на Hero Lair (terrain 35) его
    /// можно сбросить даже не на свою землю (`DropValidator.canDrop`).
    #[test]
    fn tool_creature_pickable_by_any_keeper_and_droppable_on_hero_lair() {
        let (_kwd, mut world) = fixture();
        let good = GOOD_PLAYER_ID as u8;
        let id = world.push_test_creature([2.0, 2.0], good, false, true);
        world.creatures[id.0].tool = true;
        // Не-хранитель (ниже KEEPER1 и не контролёр) — нельзя.
        assert_eq!(world.take_hand_creature_by_id(2, id), None);
        // Любой хранитель — можно.
        assert_eq!(world.take_hand_creature_by_id(OWNER, id), Some(id));

        world.tile_mut(5, 5).unwrap().terrain_id = HERO_LAIR_TERRAIN_ID;
        assert!(world.drop_hand_creature_at_for_player(id, (5, 5), OWNER));
    }

    /// `CreatureFallSystem.processTick`: касание пола публикует
    /// `CREATURE_LAND` о существе в точке приземления.
    #[test]
    fn landing_emits_creature_land_event() {
        use crate::world::{GameEventEntity, GameEventType};

        let (kwd, mut world) = fixture();
        let id = world.push_test_creature([2.0, 2.0], OWNER, false, true);
        world.creatures[id.0].hand_carried = true;
        assert!(world.drop_hand_creature_at_for_player(id, (2, 2), OWNER));
        world.take_game_events();

        for _ in 0..600 {
            world.tick_creature_fall(&kwd, STEERING_TICK);
            if !world.creature(id).expect("creature").is_falling() {
                break;
            }
        }

        let events = world.take_game_events();
        let land = events
            .iter()
            .find(|event| event.event_type == GameEventType::CreatureLand)
            .expect("CREATURE_LAND");
        assert_eq!(land.subject_kind, Some(crate::world::ThingFlag::Creature));
        assert_eq!(land.subject_id, 1);
        assert_eq!(land.entity, Some(GameEventEntity::Creature(id)));
        assert_eq!(land.tile, Some((2, 2)));
        assert_eq!(land.position.map(|p| p[1]), Some(FLOOR_HEIGHT));
    }

    /// C6/N2: `Leave.executeTask` оставляет `falling`; `PORTAL_DROP`
    /// проваливает существо сквозь пол и удаляет его из мира.
    #[test]
    fn portal_drop_removes_creature_from_world() {
        let (kwd, mut world) = fixture();
        let id = world.push_test_creature([2.0, 2.0], OWNER, false, true);
        // Порт `Leave.executeTask`: `new CreatureFall(PORTAL_DROP)`.
        world.creatures[id.0].falling = true;
        world.take_game_events();

        for _ in 0..600 {
            world.tick_creature_fall(&kwd, STEERING_TICK);
            if world.creature(id).expect("creature").removed {
                break;
            }
        }

        let creature = world.creature(id).expect("creature");
        assert!(creature.removed);
        assert!(!creature.is_falling());
        assert!(world.creatures().all(|(other, _)| other != id));
        // `CreatureFallSystem`: CREATURE_LAND на касании пола, затем
        // `leaveDungeon` -> CREATURE_LEFT (оба события, как в Java).
        let events = world.take_game_events();
        assert_eq!(events.len(), 2);
        assert!(events
            .iter()
            .any(|event| event.event_type == GameEventType::CreatureLand));
        let left = events
            .iter()
            .find(|event| event.event_type == GameEventType::CreatureLeft)
            .expect("CREATURE_LEFT");
        assert_eq!(left.player, Some(OWNER));
        assert_eq!(left.subject_id, 1);
    }

    /// C8: `getResearchPerTick` добавляет
    /// `ticksPerSec² * процент * points / 100` на первом такте секунды, а
    /// между ними отдаёт сырые очки.
    #[test]
    fn slapped_creature_researches_faster_once_a_second() {
        let (mut kwd, mut world) = fixture();
        kwd.vars.variables.insert(
            MiscType::IncreasedWorkRatePecentageFromSlapping.value(),
            MiscVariable::with_raw(
                MiscType::IncreasedWorkRatePecentageFromSlapping.value(),
                100,
                0,
                0,
            ),
        );
        let id = world.push_test_creature([2.0, 2.0], OWNER, false, false);
        world.creatures[id.0].research_per_tick = 3;

        // Без `Slapped` бонуса нет.
        assert_eq!(world.research_per_tick_for(&kwd, id, 1.0), 3);

        // Шлепок в 0 с: на такте 15 (половина секунды) — ещё сырые очки.
        world.creatures[id.0].slap_started_at = Some(0.0);
        assert_eq!(world.research_per_tick_for(&kwd, id, 0.5), 3);
        // На первом такте секунды: 3 + 30² * 100 * 3 / 100.
        assert_eq!(world.research_per_tick_for(&kwd, id, 1.0), 3 + 2700);
    }

    /// C23: `CreatureAttraction.isSatisfied` — комнаты заданного типа и
    /// владельца, золото и мана; `CREATURE` не мешает.
    #[test]
    fn creature_attraction_checks_rooms_gold_and_mana() {
        let (_kwd, mut world) = fixture();
        let room_requirement = Attraction {
            r#type: AttractionType::Room,
            room_id: Some(7),
            room_size: Some(3),
            ..Attraction::default()
        };
        let creature = Creature {
            attractions: [room_requirement, Attraction::default()],
            ..Creature::default()
        };

        // Комнат нет — требование не выполнено.
        assert!(!world.creature_attraction_satisfied(&creature, OWNER));
        world.rooms.push(RoomInstance {
            room_id: 7,
            terrain_id: 1,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates: vec![(0, 0), (1, 0), (2, 0)],
            owner_id: OWNER,
            health: 100,
            max_health: 100,
            destroyed: false,
            wall_sections: Vec::new(),
        });
        assert!(world.creature_attraction_satisfied(&creature, OWNER));
        // Чужие комнаты не считаются.
        assert!(!world.creature_attraction_satisfied(&creature, 4));

        // Золото и мана.
        let gold_creature = Creature {
            attractions: [
                Attraction {
                    r#type: AttractionType::Gold,
                    room_id: None,
                    room_size: None,
                    amount: Some(50),
                },
                Attraction::default(),
            ],
            ..Creature::default()
        };
        world.research.keeper_mut(OWNER).unwrap().set_gold(49);
        assert!(!world.creature_attraction_satisfied(&gold_creature, OWNER));
        world.research.keeper_mut(OWNER).unwrap().set_gold(50);
        assert!(world.creature_attraction_satisfied(&gold_creature, OWNER));

        let mana_creature = Creature {
            attractions: [
                Attraction {
                    r#type: AttractionType::Mana,
                    room_id: None,
                    room_size: None,
                    amount: Some(30),
                },
                Attraction::default(),
            ],
            ..Creature::default()
        };
        world.research.keeper_mut(OWNER).unwrap().set_mana(29);
        assert!(!world.creature_attraction_satisfied(&mana_creature, OWNER));
        world.research.keeper_mut(OWNER).unwrap().set_mana(30);
        assert!(world.creature_attraction_satisfied(&mana_creature, OWNER));
    }

    /// C17: первые 50 секунд Жнец бесплатен, затем дренаж через mana-хук;
    /// при нехватке маны уходит и исчезает через 6 секунд.
    #[test]
    fn summoned_reaper_pays_after_delay_and_leaves_when_broke() {
        let (kwd, mut world) = fixture();
        let id = world.push_test_creature([2.0, 2.0], OWNER, false, false);
        world.research.keeper_mut(OWNER).unwrap().set_mana(100);
        assert!(world.summon_reaper(id, 0.0, 0.0, 10));

        // 49-я секунда: ещё бесплатно.
        world.tick_summoned_reapers(&kwd, 49.0);
        assert_eq!(world.creatures[id.0].mana_generation, 0);
        assert!(!world.summoned_reaper(id).unwrap().is_paying());
        assert!(!world.summoned_reaper(id).unwrap().is_leaving());

        // 50-я: начинается дренаж; проверка маны — только через секунду.
        world.tick_summoned_reapers(&kwd, 50.0);
        assert_eq!(world.creatures[id.0].mana_generation, -10);
        assert!(world.summoned_reaper(id).unwrap().is_paying());
        world.tick_summoned_reapers(&kwd, 50.5);
        assert!(!world.summoned_reaper(id).unwrap().is_leaving());

        // Маны меньше цены — Жнец уходит, дренаж снят.
        world.research.keeper_mut(OWNER).unwrap().set_mana(5);
        world.tick_summoned_reapers(&kwd, 51.0);
        let reaper = world.summoned_reaper(id).unwrap();
        assert!(reaper.is_leaving());
        assert!(!reaper.is_paying());
        assert_eq!(world.creatures[id.0].mana_generation, 0);
        assert_eq!(world.creatures[id.0].ai_state, None);

        world.tick_summoned_reapers(&kwd, 56.9);
        assert!(!world.creature(id).unwrap().removed);
        world.tick_summoned_reapers(&kwd, 57.0);
        assert!(world.creature(id).unwrap().removed);
    }

    /// C17: Жнец с ограниченным сроком уходит по таймеру, а шлепок
    /// отправляет его обратно досрочно.
    #[test]
    fn summoned_reaper_leaves_on_lifetime_or_slap() {
        let (kwd, mut world) = fixture();
        let id = world.push_test_creature([2.0, 2.0], OWNER, false, false);
        // `lifetime` важнее дренажа: маны не требуется.
        assert!(world.summon_reaper(id, 0.0, 10.0, 10));
        world.tick_summoned_reapers(&kwd, 9.0);
        assert!(!world.summoned_reaper(id).unwrap().is_leaving());
        world.tick_summoned_reapers(&kwd, 10.0);
        assert!(world.summoned_reaper(id).unwrap().is_leaving());
        // Дренаж за бесплатный срок не включался.
        assert_eq!(world.creatures[id.0].mana_generation, 0);

        let slapped = world.push_test_creature([3.0, 3.0], OWNER, false, false);
        assert!(world.summon_reaper(slapped, 5.0, 100.0, 0));
        world.creatures[slapped.0].slap_started_at = Some(6.0);
        world.tick_summoned_reapers(&kwd, 6.0);
        assert!(world.summoned_reaper(slapped).unwrap().is_leaving());
    }

    /// `ReaperAi.think`: свободный Жнец без врагов и Сердец уходит
    /// (`think == false` -> `leave`), а с врагом — ставит `FIGHT` на
    /// ближайшую цель. Локальный rng такта засеян `logic_tick ^ (index+1)*31`:
    /// у первого существа `logic_tick = 1` даёт `nextInt(3) != 0` (не wander).
    #[test]
    fn summoned_reaper_fights_nearest_enemy_or_leaves() {
        let (kwd, mut world) = fixture();
        let reaper = world.push_test_creature([1.0, 2.0], OWNER, false, false);
        world.creatures[reaper.0].ai_state = Some(AiState::Idle);
        assert!(world.summon_reaper(reaper, 0.0, 0.0, 0));
        world.logic_tick = 1;

        // Врагов и Сердец нет — Жнец уходит.
        world.tick_summoned_reapers(&kwd, 1.0);
        assert!(world.summoned_reaper(reaper).unwrap().is_leaving());

        // Снова свободный Жнец, рядом два врага: цель — ближайший.
        let (kwd, mut world) = fixture();
        let reaper = world.push_test_creature([1.0, 2.0], OWNER, false, false);
        world.creatures[reaper.0].ai_state = Some(AiState::Idle);
        assert!(world.summon_reaper(reaper, 0.0, 0.0, 0));
        let far = world.push_test_creature([5.0, 2.0], 4, false, false);
        let near = world.push_test_creature([3.0, 2.0], 4, false, false);
        world.logic_tick = 1;

        world.tick_summoned_reapers(&kwd, 1.0);
        let creature = world.creature(reaper).unwrap();
        assert_eq!(creature.attack_target, Some(near));
        assert_ne!(creature.attack_target, Some(far));
        assert_eq!(creature.ai_state, Some(AiState::Fight));
        assert!(!world.summoned_reaper(reaper).unwrap().is_leaving());
    }

    /// Мир 5×1 со своей дверью на (1, 0); дверь на (2, 0) — игрока 4,
    /// на (3, 0) — игрока 5.
    fn door_world(locked: bool) -> (KwdFile, World) {
        use ok_assets::kwd::catalog2::Door;
        use ok_assets::kwd::terrain::Terrain;
        use ok_assets::kwd::things::{DoorThing, Thing};

        let door = |x, player_id| {
            Thing::Door(DoorThing {
                pos_x: x,
                pos_y: 0,
                door_id: 1,
                player_id,
                flag: u8::from(locked),
                ..DoorThing::default()
            })
        };
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 5,
                height: 1,
                // Дверь встаёт только на земле владельца (`WorldDoor::stands`):
                // тайлы 1/2/3 — своих дверей 3/4/5.
                tiles: [OWNER, OWNER, 4, 5, OWNER]
                    .into_iter()
                    .map(|player_id| Tile {
                        terrain_id: 1,
                        player_id,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(
                    1,
                    Terrain {
                        terrain_id: 1,
                        flags: terrain_flag::OWNABLE,
                        ..Terrain::default()
                    },
                )]
                .into(),
            ),
            doors: Some(
                [(
                    1,
                    Door {
                        flags: 0x0040,
                        health: 100,
                        door_id: 1,
                        ..Door::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![door(1, OWNER), door(2, 4), door(3, 5)]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER, 4, 5]).expect("world");
        (kwd, world)
    }

    /// Порт `PositionSystem.pushBack`: маршрут проложен сквозь дверь,
    /// дверь заперлась на пути — существо откатывается в центр
    /// предыдущего тайла, маршрут снят.
    #[test]
    fn steering_pushes_back_out_of_door_locked_mid_route() {
        let (kwd, mut world) = door_world(false);
        let id = world.push_test_creature([0.0, 0.0], OWNER, false, true);
        world.creatures[id.0].navigation = Some(Route {
            target: (4, 0),
            face: None,
            waypoints: vec![[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [3.0, 0.0], [4.0, 0.0]],
        });
        // Дверь запирается, когда существо уже в пути.
        let door = world.doors_at((1, 0)).next().expect("door").0;
        assert!(world.toggle_door_lock(door, OWNER));

        for _ in 0..1200 {
            world.tick_creature_steering(&kwd, STEERING_TICK);
            if world.creatures[id.0].navigation.is_none() {
                break;
            }
        }

        let creature = world.creature(id).expect("creature");
        assert!(creature.navigation().is_none());
        assert_eq!(creature.pose.position, [0.0, 0.0]);
    }

    /// `CreatureController.canBreakDoor`: сторона с `Turncoat` ломает
    /// двери того, с кем воюет её хранитель, — включая владельца вне
    /// списка игроков; свои двери не ломает никогда.
    #[test]
    fn turncoat_side_breaks_correct_doors() {
        let (kwd, mut world) = door_world(true);
        let id = world.push_test_creature([0.0, 0.0], OWNER, false, false);
        world.creatures[id.0].fighter = true;
        let (own_door, enemy_door, outsider_door) = (
            world.doors_at((1, 0)).next().expect("own").0,
            world.doors_at((2, 0)).next().expect("enemy").0,
            world.doors_at((3, 0)).next().expect("outsider").0,
        );

        let agent = world.creature_agent(&kwd, world.creature(id).unwrap());
        assert!(!agent.can_break_door(&world, own_door));
        assert!(agent.can_break_door(&world, enemy_door));
        assert!(agent.can_break_door(&world, outsider_door));
        // Кандидаты не ограничены списком игроков: владелец 6 в мире
        // отсутствует, но враг он по `Keeper.isEnemy` точно так же.
        assert!(agent.enemy_owners.contains(&6));
        assert!(!agent.enemy_owners.contains(&NEUTRAL_PLAYER_ID));

        // Turncoat на сторону 4: враги теперь у хранителя 4.
        assert!(world.turncoat_creature(id, 4, 100.0));
        let agent = world.creature_agent(&kwd, world.creature(id).unwrap());
        assert!(agent.can_break_door(&world, own_door));
        assert!(!agent.can_break_door(&world, enemy_door));
        assert!(agent.can_break_door(&world, outsider_door));

        // Союз хранителей в рантайме снимает врага целиком.
        world.turncoat_creature(id, OWNER, 100.0);
        world.keeper_mut(OWNER).unwrap().create_alliance(4);
        let agent = world.creature_agent(&kwd, world.creature(id).unwrap());
        assert!(!agent.can_break_door(&world, own_door));
        assert!(!agent.can_break_door(&world, enemy_door));
        assert!(agent.can_break_door(&world, outsider_door));
    }

    /// `Tunneller`/`PartyController`: герой-рабочий и партия с рабочим
    /// прокладывают путь сквозь копаемую (5.0) и пробиваемую (6.0)
    /// породу, по диагонали в туннельном режиме не ходят.
    #[test]
    fn worker_and_party_worker_agents_tunnel_without_diagonal() {
        use crate::navigation::get_cost;
        use ok_assets::kwd::terrain::Terrain;

        const LAND: u8 = 1;
        const DIG_ROCK: u8 = 2;
        const WALL: u8 = 3;
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 4,
                height: 1,
                tiles: [LAND, DIG_ROCK, WALL, LAND]
                    .into_iter()
                    .map(|terrain_id| Tile {
                        terrain_id,
                        player_id: 1,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (
                        LAND,
                        Terrain {
                            terrain_id: LAND,
                            flags: terrain_flag::OWNABLE,
                            ..Terrain::default()
                        },
                    ),
                    (
                        DIG_ROCK,
                        Terrain {
                            terrain_id: DIG_ROCK,
                            flags: terrain_flag::SOLID | terrain_flag::DWARF_CAN_DIG_THROUGH,
                            ..Terrain::default()
                        },
                    ),
                    (
                        WALL,
                        Terrain {
                            terrain_id: WALL,
                            flags: terrain_flag::SOLID | terrain_flag::ATTACKABLE,
                            ..Terrain::default()
                        },
                    ),
                ]
                .into(),
            ),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[1, OWNER]).expect("world");
        // Герой-гном (рабочий стороны Добра) в одиночку — `Tunneller`.
        let dwarf = world.push_test_creature([0.0, 0.0], 1, true, false);
        // Боец той же геройской партии с гномом.
        let knight = world.push_test_creature([0.0, 0.0], 1, false, false);
        world.creatures[dwarf.0].hero_party_id = 7;
        world.creatures[knight.0].hero_party_id = 7;
        world.creatures[dwarf.0].party_id = Some(1);
        world.creatures[knight.0].party_id = Some(1);

        for (id, label) in [(dwarf, "dwarf"), (knight, "party knight")] {
            let agent = world.creature_agent(&kwd, world.creature(id).unwrap());
            assert!(agent.can_tunnel(), "{label} должен туннелировать");
            let walking = world.walking_agent(&kwd, world.creature(id).unwrap());
            assert!(PathFinder::new(&world, &kwd, walking).find_path((0, 0), (3, 0)).is_none());
            assert!(!agent.movement().can_move_diagonally, "{label}: без диагонали");
            let path = PathFinder::new(&world, &kwd, agent)
                .find_path((0, 0), (3, 0))
                .unwrap_or_else(|| panic!("{label}: путь сквозь породу"));
            assert_eq!(path.points, vec![(0, 0), (1, 0), (2, 0), (3, 0)], "{label}");
            let agent = world.creature_agent(&kwd, world.creature(id).unwrap());
            assert_eq!(
                get_cost(&world, &kwd, &agent, Some((0, 0)), (1, 0), false),
                Some(5.0),
                "{label}: рытьё"
            );
            assert_eq!(
                get_cost(&world, &kwd, &agent, Some((1, 0)), (2, 0), false),
                Some(6.0),
                "{label}: пробивание"
            );
        }

        // Две волны одной записи KWD не делят гномов.
        world.creatures[dwarf.0].party_id = Some(1);
        world.creatures[knight.0].party_id = Some(2);
        assert!(!world.creature_agent(&kwd, &world.creatures[knight.0]).can_tunnel());

        // Обычный герой без рабочих в партии путь сквозь породу не находит.
        let loner = world.push_test_creature([0.0, 0.0], 1, false, false);
        let agent = world.creature_agent(&kwd, world.creature(loner).unwrap());
        assert!(!agent.can_tunnel());
        assert!(agent.movement().can_move_diagonally);
        assert!(PathFinder::new(&world, &kwd, agent)
            .find_path((0, 0), (3, 0))
            .is_none());
    }

    /// `CreatureController.knockDown`: длительность —
    /// `max(stunDuration, FALLBACK) + GET_UP`; спящего в логове
    /// (`CreatureRecuperating`) не сбивают.
    #[test]
    fn knock_down_uses_max_stun_and_spares_sleeping() {
        let (kwd, mut world) = fixture();
        let id = world.push_test_creature([2.0, 2.0], OWNER, false, false);
        // Каталога у тестового существа нет: анимации FALLBACK/GET_UP — 0.
        world.creatures[id.0].stun_duration = 2.5;
        world.knock_down(&kwd, id);
        let creature = world.creature(id).expect("creature");
        assert_eq!(creature.fall_recovery, Some(2.5));
        assert!(creature.falling);

        let sleeper = world.push_test_creature([3.0, 3.0], OWNER, false, false);
        world.creatures[sleeper.0].stun_duration = 2.5;
        world.creatures[sleeper.0].recuperating = Some(crate::world::CreatureRecuperating {
            start_time: 0.0,
            health_check_time: 0.0,
            mood_check_time: 0.0,
        });
        world.knock_down(&kwd, sleeper);
        let creature = world.creature(sleeper).expect("creature");
        assert_eq!(creature.fall_recovery, None);
        assert!(!creature.falling);
    }

    /// Приземление в такте касания пола отсчёт `FALLEN` не тратит:
    /// `fall_recovery` полон в такт приземления.
    #[test]
    fn landing_tick_does_not_spend_fall_recovery() {
        let (kwd, mut world) = fixture();
        let id = world.push_test_creature([2.0, 2.0], OWNER, false, true);
        world.creatures[id.0].stun_duration = 1.0;
        world.creatures[id.0].hand_carried = true;
        assert!(world.drop_hand_creature_at_for_player(id, (2, 2), OWNER));

        for _ in 0..600 {
            world.tick_creature_fall(&kwd, STEERING_TICK);
            if world.creature(id).expect("creature").fall_recovery.is_some() {
                break;
            }
        }
        assert_eq!(
            world.creature(id).expect("creature").fall_recovery,
            Some(1.0)
        );
        world.tick_creature_fall(&kwd, STEERING_TICK);
        let left = world.creature(id).expect("creature").fall_recovery.expect("recovery");
        assert!(left < 1.0 && left > 1.0 - 2.0 * STEERING_TICK, "left={left}");
    }
}

//! Порт `Keeper` (`toniarts.openkeeper.game.data.Keeper`).
//!
//! «Ваш дружелюбный сосед-хранитель, или нет». Java-класс хранит экономику
//! игрока (золото, мана, лимиты порталов), исследования и союзы. Поля и
//! правила повторяют оригинал; сериализация jME (`write`/`read`) будет
//! добавлена вместе с системой сохранений.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use ok_assets::kwd::catalog::{AiType, Player};

use crate::researchable::{ResearchableEntity, ResearchableType};

/// Порт `Player.GOOD_PLAYER_ID`.
pub const GOOD_PLAYER_ID: i16 = 1;
/// Порт `Player.NEUTRAL_PLAYER_ID`.
pub const NEUTRAL_PLAYER_ID: i16 = 2;
/// Порт `Player.KEEPER1_ID`.
pub const KEEPER1_ID: i16 = 3;
/// Порт `Player.KEEPER2_ID`.
pub const KEEPER2_ID: i16 = 4;
/// Порт `Player.KEEPER3_ID`.
pub const KEEPER3_ID: i16 = 5;
/// Порт `Player.KEEPER4_ID`.
pub const KEEPER4_ID: i16 = 6;
/// Порт `Player.KEEPER5_ID`.
pub const KEEPER5_ID: i16 = 7;

/// Порт `Keeper`.
#[derive(Debug, Clone)]
pub struct Keeper {
    ai: bool,
    ai_type: AiType,

    gold: i32,
    gold_mined: i32,
    mana: i32,
    mana_gain: i32,
    mana_loose: i32,
    max_mana: i32,
    attracted_creatures: i32,
    portal_creature_capacity: i32,
    /// Порт `PlayerRoomControl.portalsOpen`: порталы открыты для притяжения
    /// существ (`CreatureSpawnSystem`).
    portals_open: bool,
    dungeon_heart_location: Option<(i32, i32)>,
    possession: bool,
    available_rooms: Vec<ResearchableEntity>,
    available_spells: Vec<ResearchableEntity>,
    available_creatures: Vec<i16>,
    available_doors: Vec<ResearchableEntity>,
    available_traps: Vec<ResearchableEntity>,
    current_research: Option<CurrentResearch>,

    player: Option<Player>,
    id: i16,
    destroyed: bool,
    killer_id: i16,
    /// Java `transient boolean resultSet` — не сохраняется.
    result_set: bool,
    /// Результат, зафиксированный скриптом уровня (`WIN_GAME`/`LOSE_GAME`
    /// -> `GameController.endGame(playerId, win)`): `Some(true)` — победа,
    /// `Some(false)` — поражение. В Java сам `win` хранит только глобальный
    /// `GameResult` контроллера; здесь значение держит хранитель, чтобы
    /// `World::game_result` мог отдать ему приоритет над выводом из
    /// уничтожения Сердец. `claim_result` без значения (пути поражения в
    /// `defeat.rs`) оставляет поле пустым — тогда работает вывод.
    claimed_win: Option<bool>,
    allies: HashSet<i16>,
}

#[derive(Debug, Clone)]
enum CurrentResearch {
    /// Как в Java, цель — тот же предмет, который хранится в списке доступных.
    Available(ResearchableType, i16),
    /// Если предмет убрали из списка, Java удерживает ссылку на него до смены цели.
    Detached(ResearchableEntity),
}

impl Default for Keeper {
    /// Порт конструктора `Keeper()`.
    fn default() -> Self {
        Self {
            ai: false,
            ai_type: AiType::MasterKeeper,
            gold: 0,
            gold_mined: 0,
            mana: 0,
            mana_gain: 0,
            mana_loose: 0,
            max_mana: 0,
            attracted_creatures: 0,
            portal_creature_capacity: 0,
            portals_open: true,
            dungeon_heart_location: None,
            possession: false,
            available_rooms: Vec::new(),
            available_spells: Vec::new(),
            available_creatures: Vec::new(),
            available_doors: Vec::new(),
            available_traps: Vec::new(),
            current_research: None,
            player: None,
            id: 0,
            destroyed: false,
            killer_id: 0,
            result_set: false,
            claimed_win: None,
            allies: HashSet::with_capacity(4),
        }
    }
}

impl Keeper {
    /// Порт конструктора `Keeper(boolean ai, short id)`.
    pub fn with_ai(ai: bool, id: i16) -> Self {
        Self {
            ai,
            id,
            ..Self::default()
        }
    }

    /// Порт конструктора `Keeper(Player player)`.
    ///
    /// Как и в Java, из игрока берётся только id; `ai` и `aiType` остаются
    /// значениями по умолчанию, а `player` можно заменить через `set_player`.
    pub fn from_player(player: &Player) -> Self {
        Self {
            player: Some(player.clone()),
            id: player.player_id as i16,
            ..Self::default()
        }
    }

    pub fn id(&self) -> i16 {
        self.id
    }

    pub fn set_id(&mut self, id: i16) {
        self.id = id;
    }

    pub fn player(&self) -> Option<&Player> {
        self.player.as_ref()
    }

    pub fn set_player(&mut self, player: Player) {
        self.player = Some(player);
    }

    pub fn gold_mined(&self) -> i32 {
        self.gold_mined
    }

    pub fn set_gold_mined(&mut self, gold_mined: i32) {
        self.gold_mined = gold_mined;
    }

    pub fn set_mana_gain(&mut self, mana_gain: i32) {
        self.mana_gain = mana_gain;
    }

    pub fn mana_gain(&self) -> i32 {
        self.mana_gain
    }

    pub fn set_mana_loose(&mut self, mana_loose: i32) {
        self.mana_loose = mana_loose;
    }

    pub fn mana_loose(&self) -> i32 {
        self.mana_loose
    }

    /// Порт `isDestroyed`.
    pub fn is_destroyed(&self) -> bool {
        self.destroyed
    }

    /// Порт `setDestroyed(short killerId)`: сердце подземелья уничтожено.
    pub fn set_destroyed(&mut self, killer_id: i16) {
        self.destroyed = true;
        self.killer_id = killer_id;
    }

    /// Порт `getKillerId`: 0, если игрок не уничтожен или убийца неизвестен.
    pub fn killer_id(&self) -> i16 {
        self.killer_id
    }

    /// Порт `isKilledBy(short playerId)`.
    pub fn is_killed_by(&self, player_id: i16) -> bool {
        self.destroyed && (player_id == 0 || player_id == self.killer_id)
    }

    /// Порт `claimResult`: результат игры выставляется только один раз.
    pub fn claim_result(&mut self) -> bool {
        let first = !self.result_set;
        self.result_set = true;
        first
    }

    /// Порт `GameController.endGame(playerId, win)` (`GameController.java:357-372`):
    /// первый результат побеждает (`claimResult`), повторные вызовы его не
    /// меняют. Возвращает `true`, только если результат зафиксирован сейчас.
    pub fn claim_result_with(&mut self, win: bool) -> bool {
        if self.result_set {
            return false;
        }
        self.result_set = true;
        self.claimed_win = Some(win);
        true
    }

    /// Зафиксированный скриптом результат (`win == true` — победа), если его
    /// выставлял `claim_result_with`.
    pub fn claimed_result(&self) -> Option<bool> {
        self.claimed_win
    }

    /// Выставлялся ли результат вообще (`resultSet`), включая бессмысленный
    /// `claim_result` путей поражения.
    pub fn result_claimed(&self) -> bool {
        self.result_set
    }

    pub fn ai_type(&self) -> AiType {
        self.ai_type
    }

    pub fn set_ai_type(&mut self, ai_type: AiType) {
        self.ai_type = ai_type;
    }

    pub fn is_ai(&self) -> bool {
        self.ai
    }

    /// Порт `isEnemy(short playerId)`.
    pub fn is_enemy(&self, player_id: i16) -> bool {
        if player_id == self.id
            || player_id == NEUTRAL_PLAYER_ID
            || self.id == NEUTRAL_PLAYER_ID
        {
            return false; // У нейтрального игрока нет врагов.
        }
        !self.allies.contains(&player_id)
    }

    /// Порт `isAlly(short playerId)`.
    pub fn is_ally(&self, player_id: i16) -> bool {
        self.id == player_id || self.allies.contains(&player_id)
    }

    /// Порт `createAlliance(short playerId)`.
    pub fn create_alliance(&mut self, player_id: i16) {
        self.allies.insert(player_id);
    }

    /// Порт `breakAlliance(short playerId)`.
    pub fn break_alliance(&mut self, player_id: i16) {
        self.allies.remove(&player_id);
    }

    pub fn gold(&self) -> i32 {
        self.gold
    }

    pub fn mana(&self) -> i32 {
        self.mana
    }

    pub fn set_gold(&mut self, gold: i32) {
        self.gold = gold;
    }

    pub fn set_mana(&mut self, mana: i32) {
        self.mana = mana;
    }

    pub fn max_mana(&self) -> i32 {
        self.max_mana
    }

    pub fn set_max_mana(&mut self, max_mana: i32) {
        self.max_mana = max_mana;
    }

    /// Порт `getAttractedCreatures`: существа, пришедшие через порталы.
    pub fn attracted_creatures(&self) -> i32 {
        self.attracted_creatures
    }

    /// Порт `getPortalCreatureCapacity`: лимит порталов.
    pub fn portal_creature_capacity(&self) -> i32 {
        self.portal_creature_capacity
    }

    /// Порт `PlayerRoomControl.isPortalsOpen`.
    pub fn portals_open(&self) -> bool {
        self.portals_open
    }

    /// Порт `PlayerRoomControl.setPortalsOpen`.
    pub fn set_portals_open(&mut self, open: bool) {
        self.portals_open = open;
    }

    /// Порт `setPortalCreatures(int, int)`.
    pub fn set_portal_creatures(
        &mut self,
        attracted_creatures: i32,
        portal_creature_capacity: i32,
    ) {
        self.attracted_creatures = attracted_creatures;
        self.portal_creature_capacity = portal_creature_capacity;
    }

    pub fn dungeon_heart_location(&self) -> Option<(i32, i32)> {
        self.dungeon_heart_location
    }

    pub fn set_dungeon_heart_location(&mut self, location: Option<(i32, i32)>) {
        self.dungeon_heart_location = location;
    }

    pub fn is_possession(&self) -> bool {
        self.possession
    }

    pub fn set_possession(&mut self, possession: bool) {
        self.possession = possession;
    }

    pub fn available_rooms(&self) -> &[ResearchableEntity] {
        &self.available_rooms
    }

    pub fn available_spells(&self) -> &[ResearchableEntity] {
        &self.available_spells
    }

    pub fn available_creatures(&self) -> &[i16] {
        &self.available_creatures
    }

    pub fn available_creatures_mut(&mut self) -> &mut Vec<i16> {
        &mut self.available_creatures
    }

    pub fn available_doors(&self) -> &[ResearchableEntity] {
        &self.available_doors
    }

    pub fn available_traps(&self) -> &[ResearchableEntity] {
        &self.available_traps
    }

    pub fn available_researchables(&self, kind: ResearchableType) -> &[ResearchableEntity] {
        match kind {
            ResearchableType::Room => self.available_rooms(),
            ResearchableType::Spell => self.available_spells(),
            ResearchableType::Door => self.available_doors(),
            ResearchableType::Trap => self.available_traps(),
        }
    }

    fn available_researchables_mut(
        &mut self,
        kind: ResearchableType,
    ) -> &mut Vec<ResearchableEntity> {
        match kind {
            ResearchableType::Room => &mut self.available_rooms,
            ResearchableType::Spell => &mut self.available_spells,
            ResearchableType::Door => &mut self.available_doors,
            ResearchableType::Trap => &mut self.available_traps,
        }
    }

    /// Добавляет предмет в список игрока. У каждого типа id уникальны.
    pub fn add_available_researchable(&mut self, entity: ResearchableEntity) -> bool {
        let Some(kind) = entity.researchable_type() else {
            return false;
        };
        let entries = self.available_researchables_mut(kind);
        if entries.iter().any(|entry| entry.id() == entity.id()) {
            return false;
        }
        entries.push(entity);
        true
    }

    /// Убирает предмет из пула, не прерывая уже выбранное исследование.
    pub fn remove_available_researchable(&mut self, kind: ResearchableType, id: i16) -> bool {
        let entries = self.available_researchables_mut(kind);
        let Some(index) = entries.iter().position(|entry| entry.id() == id) else {
            return false;
        };
        let entry = entries.remove(index);
        if matches!(self.current_research, Some(CurrentResearch::Available(k, i)) if k == kind && i == id)
        {
            self.current_research = Some(CurrentResearch::Detached(entry));
        }
        true
    }

    pub fn available_researchable(
        &self,
        kind: ResearchableType,
        id: i16,
    ) -> Option<&ResearchableEntity> {
        self.available_researchables(kind)
            .iter()
            .find(|entry| entry.id() == id)
    }

    /// Доступ к состоянию предмета (например, к открытию после появления книги).
    pub fn available_researchable_mut(
        &mut self,
        kind: ResearchableType,
        id: i16,
    ) -> Option<&mut ResearchableEntity> {
        self.available_researchables_mut(kind)
            .iter_mut()
            .find(|entry| entry.id() == id)
    }

    pub(crate) fn set_current_research(&mut self, target: Option<(ResearchableType, i16)>) {
        self.current_research = target.map(|(kind, id)| CurrentResearch::Available(kind, id));
    }

    pub fn current_research(&self) -> Option<&ResearchableEntity> {
        match self.current_research.as_ref()? {
            CurrentResearch::Available(kind, id) => self.available_researchable(*kind, *id),
            CurrentResearch::Detached(entry) => Some(entry),
        }
    }

    pub(crate) fn current_research_mut(&mut self) -> Option<&mut ResearchableEntity> {
        if let Some(CurrentResearch::Available(kind, id)) = self.current_research {
            return self.available_researchable_mut(kind, id);
        }
        if let Some(CurrentResearch::Detached(entry)) = &mut self.current_research {
            return Some(entry);
        }
        None
    }
}

/// Порт `toString`: идентификатор игрока.
impl std::fmt::Display for Keeper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.id)
    }
}

/// Порт `compareTo`: по id.
impl Ord for Keeper {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.id.cmp(&other.id)
    }
}

impl PartialOrd for Keeper {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Порт `equals`: только id.
impl PartialEq for Keeper {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Keeper {}

/// Порт `hashCode`: только id.
impl Hash for Keeper {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_keeper_matches_java() {
        let keeper = Keeper::default();

        assert_eq!(keeper.id(), 0);
        assert!(!keeper.is_ai());
        assert_eq!(keeper.ai_type(), AiType::MasterKeeper);
        assert_eq!(keeper.gold(), 0);
        assert_eq!(keeper.gold_mined(), 0);
        assert_eq!(keeper.mana(), 0);
        assert_eq!(keeper.mana_gain(), 0);
        assert_eq!(keeper.mana_loose(), 0);
        assert_eq!(keeper.max_mana(), 0);
        assert_eq!(keeper.attracted_creatures(), 0);
        assert_eq!(keeper.portal_creature_capacity(), 0);
        assert_eq!(keeper.dungeon_heart_location(), None);
        assert!(!keeper.is_possession());
        assert!(keeper.available_rooms().is_empty());
        assert!(keeper.available_spells().is_empty());
        assert!(keeper.available_creatures().is_empty());
        assert!(keeper.available_doors().is_empty());
        assert!(keeper.available_traps().is_empty());
        assert!(keeper.current_research().is_none());
        assert!(keeper.player().is_none());
        assert!(!keeper.is_destroyed());
        assert_eq!(keeper.killer_id(), 0);
    }

    #[test]
    fn constructors_match_java() {
        let ai = Keeper::with_ai(true, KEEPER2_ID);
        assert!(ai.is_ai());
        assert_eq!(ai.id(), KEEPER2_ID);
        assert_eq!(ai.ai_type(), AiType::MasterKeeper);

        let player = Player {
            player_id: 4,
            name: "Keeper 2".to_string(),
            ai: true,
            ..Default::default()
        };
        let keeper = Keeper::from_player(&player);
        // Java не копирует ai из Player в конструкторе Keeper(Player).
        assert!(!keeper.is_ai());
        assert_eq!(keeper.id(), 4);
        assert_eq!(keeper.player().unwrap().name, "Keeper 2");
    }

    #[test]
    fn alliances_and_enemies() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);

        assert!(!keeper.is_enemy(KEEPER1_ID)); // сам себе не враг
        assert!(!keeper.is_enemy(NEUTRAL_PLAYER_ID)); // нейтрал не враг
        assert!(keeper.is_enemy(KEEPER2_ID));
        assert!(keeper.is_ally(KEEPER1_ID));
        assert!(!keeper.is_ally(KEEPER2_ID));

        keeper.create_alliance(KEEPER2_ID);
        assert!(keeper.is_ally(KEEPER2_ID));
        assert!(!keeper.is_enemy(KEEPER2_ID));

        keeper.break_alliance(KEEPER2_ID);
        assert!(!keeper.is_ally(KEEPER2_ID));
        assert!(keeper.is_enemy(KEEPER2_ID));

        // У нейтрального игрока нет врагов.
        let neutral = Keeper::with_ai(false, NEUTRAL_PLAYER_ID);
        assert!(!neutral.is_enemy(KEEPER1_ID));
    }

    #[test]
    fn destruction_and_result_claim() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        assert!(!keeper.is_killed_by(0));

        keeper.set_destroyed(0);
        assert!(keeper.is_destroyed());
        assert_eq!(keeper.killer_id(), 0);
        assert!(keeper.is_killed_by(0));
        assert!(!keeper.is_killed_by(KEEPER2_ID));

        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        keeper.set_destroyed(KEEPER2_ID);
        assert!(keeper.is_killed_by(KEEPER2_ID));
        assert!(!keeper.is_killed_by(KEEPER1_ID));

        // Результат выставляется только один раз.
        assert!(keeper.claim_result());
        assert!(!keeper.claim_result());
    }

    #[test]
    fn claim_result_with_keeps_first_value() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        assert_eq!(keeper.claimed_result(), None);
        assert!(!keeper.result_claimed());

        assert!(keeper.claim_result_with(true));
        assert_eq!(keeper.claimed_result(), Some(true));
        assert!(keeper.result_claimed());
        // Второй результат не применяется (Java `endGame` выходит рано).
        assert!(!keeper.claim_result_with(false));
        assert_eq!(keeper.claimed_result(), Some(true));
        assert!(!keeper.claim_result());

        // Бессмысленный `claim_result` блокирует последующий скриптовый.
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        assert!(keeper.claim_result());
        assert!(!keeper.claim_result_with(true));
        assert_eq!(keeper.claimed_result(), None);
    }

    #[test]
    fn economy_and_research_accessors() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        keeper.set_gold(500);
        keeper.set_gold_mined(300);
        keeper.set_mana(20);
        keeper.set_mana_gain(2);
        keeper.set_mana_loose(1);
        keeper.set_max_mana(100);
        keeper.set_portal_creatures(3, 8);
        keeper.set_dungeon_heart_location(Some((21, 30)));
        keeper.set_possession(true);

        assert_eq!(keeper.gold(), 500);
        assert_eq!(keeper.gold_mined(), 300);
        assert_eq!(keeper.mana(), 20);
        assert_eq!(keeper.mana_gain(), 2);
        assert_eq!(keeper.mana_loose(), 1);
        assert_eq!(keeper.max_mana(), 100);
        assert_eq!(keeper.attracted_creatures(), 3);
        assert_eq!(keeper.portal_creature_capacity(), 8);
        assert_eq!(keeper.dungeon_heart_location(), Some((21, 30)));
        assert!(keeper.is_possession());

        keeper.add_available_researchable(ResearchableEntity::new(1, ResearchableType::Room));
        keeper.add_available_researchable(ResearchableEntity::player_spell(2, false));
        keeper.available_creatures_mut().push(7);
        keeper.add_available_researchable(ResearchableEntity::new(3, ResearchableType::Door));
        keeper.add_available_researchable(ResearchableEntity::new(4, ResearchableType::Trap));

        assert_eq!(keeper.available_rooms().len(), 1);
        assert_eq!(keeper.available_spells().len(), 1);
        assert_eq!(keeper.available_creatures(), &[7]);
        assert_eq!(keeper.available_doors().len(), 1);
        assert_eq!(keeper.available_traps().len(), 1);

        keeper.set_current_research(Some((ResearchableType::Room, 1)));
        assert!(std::ptr::eq(
            keeper.current_research().unwrap(),
            &keeper.available_rooms()[0]
        ));
    }

    #[test]
    fn ordering_and_equality_use_id() {
        let mut a = Keeper::with_ai(false, KEEPER1_ID);
        let mut b = Keeper::with_ai(true, KEEPER1_ID);
        let c = Keeper::with_ai(false, KEEPER2_ID);

        // Равенство и порядок — только по id, как в Java.
        assert_eq!(a, b);
        a.set_gold(100);
        b.set_gold(200);
        assert_eq!(a, b);
        assert!(a < c);
        assert_eq!(a.to_string(), "3");
    }
}

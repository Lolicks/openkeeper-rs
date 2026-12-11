//! Порт `ResearchableEntity` и `ResearchableType`
//! (`toniarts.openkeeper.game.data`).
//!
//! Наследник Java `PlayerSpell` представлен тем же типом, но создаётся
//! отдельным конструктором: он допускает улучшение. Сериализация jME пока
//! не портирована.
//!
//! Оригинал: Copyright (C) 2014-2019 OpenKeeper, GPL-3.0-or-later.

use std::hash::{Hash, Hasher};

/// Порт `ResearchableType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ResearchableType {
    Room,
    Spell,
    Door,
    Trap,
}

impl std::fmt::Display for ResearchableType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Room => "ROOM",
            Self::Spell => "SPELL",
            Self::Door => "DOOR",
            Self::Trap => "TRAP",
        })
    }
}

/// Порт `ResearchableEntity`: исследуемый предмет (комната, заклинание,
/// дверь или ловушка).
#[derive(Debug, Clone, Default)]
pub struct ResearchableEntity {
    id: i16,
    researchable_type: Option<ResearchableType>,
    discovered: bool,
    research: i32,
    upgraded: bool,
    player_spell: bool,
}

impl ResearchableEntity {
    pub fn new(id: i16, researchable_type: ResearchableType) -> Self {
        Self::with_discovered(id, false, researchable_type)
    }

    pub fn with_discovered(
        id: i16,
        discovered: bool,
        researchable_type: ResearchableType,
    ) -> Self {
        Self {
            id,
            researchable_type: Some(researchable_type),
            discovered,
            ..Self::default()
        }
    }

    /// Порт конструктора `PlayerSpell(short keeperSpellId, boolean discovered)`.
    pub fn player_spell(id: i16, discovered: bool) -> Self {
        Self {
            player_spell: true,
            ..Self::with_discovered(id, discovered, ResearchableType::Spell)
        }
    }

    pub fn id(&self) -> i16 {
        self.id
    }

    pub fn is_discovered(&self) -> bool {
        self.discovered
    }

    pub fn set_discovered(&mut self, discovered: bool) {
        self.discovered = discovered;
    }

    pub fn research(&self) -> i32 {
        self.research
    }

    pub fn set_research(&mut self, research: i32) {
        self.research = research;
    }

    pub fn researchable_type(&self) -> Option<ResearchableType> {
        self.researchable_type
    }

    pub fn is_upgraded(&self) -> bool {
        self.upgraded
    }

    pub fn set_upgraded(&mut self, upgraded: bool) {
        self.upgraded = upgraded;
    }

    /// Порт `isUpgradedable`: улучшаться могут только экземпляры `PlayerSpell`.
    pub fn is_upgradedable(&self) -> bool {
        self.player_spell
    }
}

impl std::fmt::Display for ResearchableEntity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.player_spell {
            write!(
                f,
                "PlayerSpell{{keeperSpellId={}, discovered={}, upgraded={}, research={}}}",
                self.id, self.discovered, self.upgraded, self.research
            )
        } else {
            write!(f, "ResearchableEntity{{id={}, researchableType=", self.id)?;
            match self.researchable_type {
                Some(kind) => write!(f, "{kind}")?,
                None => f.write_str("null")?,
            }
            write!(
                f,
                ", discovered={}, research={}}}",
                self.discovered, self.research
            )
        }
    }
}

/// Порт `equals`: Java-класс, id и тип исследования.
impl PartialEq for ResearchableEntity {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.researchable_type == other.researchable_type
            && self.player_spell == other.player_spell
    }
}

impl Eq for ResearchableEntity {}

/// Порт `hashCode`: только id.
impl Hash for ResearchableEntity {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::hash_map::DefaultHasher;

    fn hash_of(entity: &ResearchableEntity) -> u64 {
        let mut hasher = DefaultHasher::new();
        entity.hash(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn equality_uses_id_and_type() {
        let mut a = ResearchableEntity::new(7, ResearchableType::Room);
        let mut b = ResearchableEntity::new(7, ResearchableType::Room);
        assert_eq!(a, b);
        assert_eq!(hash_of(&a), hash_of(&b));

        // Поля исследования не участвуют в equals.
        a.set_research(100);
        b.set_discovered(true);
        assert_eq!(a, b);

        // Другой тип — другой предмет.
        let door = ResearchableEntity::new(7, ResearchableType::Door);
        assert_ne!(a, door);
    }

    #[test]
    fn defaults_and_accessors() {
        let mut entity = ResearchableEntity::default();
        assert_eq!(entity.id(), 0);
        assert_eq!(entity.researchable_type(), None);
        assert!(!entity.is_discovered());
        assert_eq!(entity.research(), 0);
        assert!(!entity.is_upgraded());
        assert!(!entity.is_upgradedable());

        entity.set_discovered(true);
        entity.set_research(42);
        entity.set_upgraded(true);
        assert!(entity.is_discovered());
        assert_eq!(entity.research(), 42);
        assert!(entity.is_upgraded());
    }

    #[test]
    fn display_matches_java() {
        let entity = ResearchableEntity::with_discovered(3, true, ResearchableType::Spell);
        assert_eq!(
            entity.to_string(),
            "ResearchableEntity{id=3, researchableType=SPELL, discovered=true, research=0}"
        );
    }

    #[test]
    fn player_spell_is_a_distinct_upgradeable_class() {
        let spell = ResearchableEntity::player_spell(3, true);
        assert!(spell.is_upgradedable());
        assert_eq!(spell.researchable_type(), Some(ResearchableType::Spell));
        assert_ne!(spell, ResearchableEntity::new(3, ResearchableType::Spell));
        assert_eq!(
            spell.to_string(),
            "PlayerSpell{keeperSpellId=3, discovered=true, upgraded=false, research=0}"
        );
    }
}

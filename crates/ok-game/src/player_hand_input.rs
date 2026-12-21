//! Authoritative keeper hand. The view only submits a pick/drop intent and
//! observes inventory/feedback; it never removes a thing from the world.

use ok_assets::kwd::{variables::MiscType, KwdFile};
use std::collections::BTreeMap;

use crate::{
    navigation::Point,
    world::{HandObject, ObjectInteractOutcome, World, WorldCreatureId, WorldObjectId},
};

pub fn hand_capacity(value: Option<i32>) -> usize {
    value.and_then(|value| usize::try_from(value).ok()).unwrap_or(64)
}

#[derive(Debug, Clone)]
pub enum HandItem {
    Object(HandObject),
    Creature(WorldCreatureId),
}

#[derive(Debug, Clone)]
pub struct HandEntry {
    /// Identifies the item observed by the click. A delayed duplicate drop
    /// must never fall through to the next item (including identical gold).
    pub serial: u64,
    pub item: HandItem,
}

#[derive(Debug, Clone, Copy)]
pub enum PickTarget {
    Creature(WorldCreatureId),
    Object(WorldObjectId),
    StoredGold { room: u32, tile: Point },
}

#[derive(Debug, Clone, Copy)]
pub enum SlapTarget {
    Creature(WorldCreatureId),
    Object(WorldObjectId),
}

#[derive(Debug, Clone, Copy)]
pub enum HandInput {
    Pick(PickTarget),
    Drop { serial: u64, tile: Point, point: [f32; 2], on: Option<WorldCreatureId> },
    GrabGold(i32),
    Slap(SlapTarget),
    ExitPossession(WorldCreatureId),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HandFeedback {
    Picked,
    /// Successful *local command*, not an ambient shot from another keeper.
    Cast,
    Tagged,
    UpdatedWorld,
    Dropped { gold: bool },
    Slapped { effect: Option<(u16, [f32; 3], u8)> },
}

#[derive(Default)]
pub(crate) struct PlayerHands {
    entries: BTreeMap<u8, Vec<HandEntry>>,
    next_serial: u64,
}

impl PlayerHands {
    pub(crate) fn entries(&self, player: u8) -> &[HandEntry] {
        self.entries.get(&player).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn objects(&self) -> impl Iterator<Item = &HandObject> {
        self.entries.values().flatten().filter_map(|entry| match &entry.item {
            HandItem::Object(object) => Some(object),
            HandItem::Creature(_) => None,
        })
    }

    fn push(&mut self, player: u8, item: HandItem) {
        self.next_serial = self.next_serial.wrapping_add(1);
        self.entries.entry(player).or_default().insert(0, HandEntry { serial: self.next_serial, item });
    }

    pub(crate) fn retain_existing(&mut self, world: &World) {
        self.entries.values_mut().for_each(|items| {
            items.retain(|entry| match entry.item {
                HandItem::Creature(id) => world.creature_is_hand_carried(id),
                HandItem::Object(_) => true,
            });
        });
    }

    pub(crate) fn apply(
        &mut self, world: &mut World, kwd: &KwdFile, player: u8, input: HandInput,
    ) -> Option<HandFeedback> {
        match input {
            HandInput::Pick(target) => {
                if self.full(world, player) { return None; }
                let item = match target {
                    PickTarget::Creature(id) =>
                        HandItem::Creature(world.take_hand_creature_by_id(player, id)?),
                    PickTarget::Object(id) => {
                        if world.interact_object_by_id(kwd, player, id) != ObjectInteractOutcome::None {
                            return Some(HandFeedback::UpdatedWorld);
                        }
                        HandItem::Object(world.take_hand_object_by_id(player, id)?)
                    }
                    PickTarget::StoredGold { room, tile } =>
                        HandItem::Object(world.take_stored_gold_for_hand(player, room, tile)?),
                };
                self.push(player, item);
                Some(HandFeedback::Picked)
            }
            HandInput::GrabGold(amount) => {
                if self.full(world, player) { return None; }
                let max = world.level_variable(MiscType::MaxGoldPileOutsideTreasury.value());
                let requested = amount.min(max).max(0);
                let taken = requested - world.substract_gold(requested, player);
                if taken <= 0 { return None; }
                self.push(player, HandItem::Object(world.hand_gold_object(taken, max).into()));
                Some(HandFeedback::Picked)
            }
            HandInput::Drop { serial, tile, point, on } => {
                let items = self.entries.get_mut(&player)?;
                let entry = items.first().filter(|entry| entry.serial == serial)?;
                let (accepted, gold) = match &entry.item {
                    HandItem::Creature(id) =>
                        (world.drop_hand_creature_with_catalog(kwd, *id, tile, point, player), false),
                    HandItem::Object(object) => (
                        world.drop_hand_object_at_position_for_player(kwd, object.clone(), tile, point, on, player),
                        object.loose_gold.is_some(),
                    ),
                };
                if !accepted { return None; }
                items.remove(0);
                Some(HandFeedback::Dropped { gold })
            }
            HandInput::Slap(target) => {
                let effect = slap_effect(world, kwd, target);
                let accepted = match target {
                    SlapTarget::Creature(id) => world.slap_creature_by(id, player),
                    SlapTarget::Object(id) => world.slap_object(kwd, id, player),
                };
                accepted.then_some(HandFeedback::Slapped { effect })
            }
            HandInput::ExitPossession(id) => {
                if world.can_control_possessed(id, player) { world.end_possession(id); }
                None
            }
        }
    }

    fn full(&self, world: &World, player: u8) -> bool {
        let limit = world.explicit_level_variable(MiscType::MaxNumberOfThingsInHand.value());
        self.entries(player).len() >= hand_capacity(limit)
    }
}

fn slap_effect(world: &World, kwd: &KwdFile, target: SlapTarget) -> Option<(u16, [f32; 3], u8)> {
    let (effect, position, owner) = match target {
        SlapTarget::Creature(id) => {
            let creature = world.creature(id)?;
            let definition = kwd.creatures.as_ref()?.get(&creature.creature_id)?;
            (definition.slap_effect_id, creature.position(), creature.owner_id)
        }
        SlapTarget::Object(id) => {
            let object = world.object(id)?;
            let definition = kwd.objects.as_ref()?.get(&object.object_id)?;
            (definition.slap_effect_id, object.position, object.owner_id)
        }
    };
    (effect != 0).then_some((effect, position, owner))
}

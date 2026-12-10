use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

use crate::importer::{Affix, BaseItem, BaseItemId, ModifierId, ModifierType, PoeData, Socketable};

/// Instrumentation for benchmarking - not used in any behavioral logic.
pub static FORWARD_CALLS: AtomicUsize = AtomicUsize::new(0);
pub static BACKWARD_CALLS: AtomicUsize = AtomicUsize::new(0);
pub static CANDIDATES_GENERATED: AtomicUsize = AtomicUsize::new(0);
pub static STATES_EXPLORED: AtomicUsize = AtomicUsize::new(0);
pub static HEAP_PEAK: AtomicUsize = AtomicUsize::new(0);
pub static RECORDS_PEAK: AtomicUsize = AtomicUsize::new(0);

pub fn reset_perf_counters() {
    FORWARD_CALLS.store(0, AtomicOrdering::Relaxed);
    BACKWARD_CALLS.store(0, AtomicOrdering::Relaxed);
    CANDIDATES_GENERATED.store(0, AtomicOrdering::Relaxed);
    STATES_EXPLORED.store(0, AtomicOrdering::Relaxed);
    HEAP_PEAK.store(0, AtomicOrdering::Relaxed);
    RECORDS_PEAK.store(0, AtomicOrdering::Relaxed);
}

pub struct RolledModifier {
    pub modifier_id: ModifierId,
    pub values: Vec<f32>,
}

pub struct CraftedItem {
    pub item_level: u8,
    pub base_item_id: BaseItemId,
    pub modifiers: Vec<RolledModifier>,
}

/// An item's rarity - gates which currencies apply (e.g. `OrbOfTransmutation`
/// only works on `Normal`, `ExaltedOrb` only on `Rare`) and, together with
/// `rarity_affix_cap`, how many prefixes/suffixes it may carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rarity {
    Normal,
    Magic,
    Rare,
}

/// The prefix/suffix cap `rarity` imposes on `base_item`. `Normal` items
/// carry no explicit modifiers, `Magic` items are capped at one of each, and
/// `Rare` items split the base item's own `max_affix` evenly between the two
/// (e.g. 6 -> 3/3 for most equipment, 4 -> 2/2 for jewels).
pub fn rarity_affix_cap(base_item: &BaseItem, rarity: Rarity) -> (u8, u8) {
    match rarity {
        Rarity::Normal => (0, 0),
        Rarity::Magic => (1, 1),
        Rarity::Rare => {
            let half = (base_item.max_affix / 2) as u8;
            (half, half)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Currency {
    OrbOfTransmutation,
    GreaterOrbOfTransmutation,
    PerfectOrbOfTransmutation,
    OrbOfAugmentation,
    GreaterOrbOfAugmentation,
    PerfectOrbOfAugmentation,
    RegalOrb,
    GreaterRegalOrb,
    PerfectRegalOrb,
    ExaltedOrb,
    GreaterExaltedOrb,
    PerfectExaltedOrb,
    ChaosOrb,
    GreaterChaosOrb,
    PerfectChaosOrb,
    OrbOfAnnulment,
    VaalOrb,
}

impl Currency {
    pub fn minimum_modifier_level(&self) -> u8 {
        match self {
            Currency::OrbOfTransmutation => 0,
            Currency::GreaterOrbOfTransmutation => 44,
            Currency::PerfectOrbOfTransmutation => 70,
            Currency::OrbOfAugmentation => 0,
            Currency::GreaterOrbOfAugmentation => 44,
            Currency::PerfectOrbOfAugmentation => 70,
            Currency::RegalOrb => 0,
            Currency::GreaterRegalOrb => 35,
            Currency::PerfectRegalOrb => 50,
            Currency::ExaltedOrb => 0,
            Currency::GreaterExaltedOrb => 35,
            Currency::PerfectExaltedOrb => 50,
            Currency::ChaosOrb => 0,
            Currency::GreaterChaosOrb => 35,
            Currency::PerfectChaosOrb => 50,
            Currency::OrbOfAnnulment => 0,
            Currency::VaalOrb => 0,
        }
    }

    pub fn forward(
        &self,
        poe_data: &PoeData,
        item: &ItemState,
        context: &CraftingContext,
    ) -> Vec<ItemState> {
        FORWARD_CALLS.fetch_add(1, AtomicOrdering::Relaxed);
        match self {
            Currency::OrbOfTransmutation
            | Currency::GreaterOrbOfTransmutation
            | Currency::PerfectOrbOfTransmutation => {
                if item.rarity != Rarity::Normal {
                    return Vec::new();
                }
                let base_item = poe_data.base_item(item.base_item_id);
                let (prefix_cap, suffix_cap) = rarity_affix_cap(base_item, Rarity::Magic);
                add_modifier_states(
                    base_item,
                    item,
                    self.minimum_modifier_level(),
                    Rarity::Magic,
                    prefix_cap,
                    suffix_cap,
                )
            }
            Currency::OrbOfAugmentation
            | Currency::GreaterOrbOfAugmentation
            | Currency::PerfectOrbOfAugmentation => {
                if item.rarity != Rarity::Magic {
                    return Vec::new();
                }
                let base_item = poe_data.base_item(item.base_item_id);
                let (prefix_cap, suffix_cap) = rarity_affix_cap(base_item, Rarity::Magic);
                add_modifier_states(
                    base_item,
                    item,
                    self.minimum_modifier_level(),
                    Rarity::Magic,
                    prefix_cap,
                    suffix_cap,
                )
            }
            Currency::RegalOrb | Currency::GreaterRegalOrb | Currency::PerfectRegalOrb => {
                if item.rarity != Rarity::Magic {
                    return Vec::new();
                }
                let base_item = poe_data.base_item(item.base_item_id);
                let (prefix_cap, suffix_cap) = rarity_affix_cap(base_item, Rarity::Rare);
                add_modifier_states(
                    base_item,
                    item,
                    self.minimum_modifier_level(),
                    Rarity::Rare,
                    prefix_cap,
                    suffix_cap,
                )
            }
            Currency::ExaltedOrb | Currency::GreaterExaltedOrb | Currency::PerfectExaltedOrb => {
                if item.rarity != Rarity::Rare {
                    return Vec::new();
                }
                let base_item = poe_data.base_item(item.base_item_id);
                let (prefix_cap, suffix_cap) = rarity_affix_cap(base_item, Rarity::Rare);
                add_modifier_states(
                    base_item,
                    item,
                    self.minimum_modifier_level(),
                    Rarity::Rare,
                    prefix_cap,
                    suffix_cap,
                )
            }
            Currency::ChaosOrb | Currency::GreaterChaosOrb | Currency::PerfectChaosOrb => {
                if item.rarity != Rarity::Rare {
                    return Vec::new();
                }
                let base_item = poe_data.base_item(item.base_item_id);
                let minimum_modifier_level = self.minimum_modifier_level();
                let (prefix_cap, suffix_cap) = rarity_affix_cap(base_item, Rarity::Rare);

                let mut possible_next_states = Vec::new();
                for removed_state in remove_modifier_states(item) {
                    // Removal probabilities are percentages, while the addition
                    // probabilities from add_modifier_states are conditional percentages.
                    let removal_probability = removed_state.probability / 100.0;

                    for mut next_state in add_modifier_states(
                        base_item,
                        &removed_state,
                        minimum_modifier_level,
                        Rarity::Rare,
                        prefix_cap,
                        suffix_cap,
                    ) {
                        next_state.probability *= removal_probability;
                        possible_next_states.push(next_state);
                    }
                }

                possible_next_states
            }
            Currency::OrbOfAnnulment => {
                if !matches!(item.rarity, Rarity::Magic | Rarity::Rare) {
                    return Vec::new();
                }
                let base_item = poe_data.base_item(item.base_item_id);
                remove_modifier_states_for_annulment(base_item, item, context.maybe_omen)
            }
            Currency::VaalOrb => todo!(),
        }
    }

    /// Returns predecessor states that could have produced `target` via this
    /// currency, each paired with the probability of that specific transition.
    fn backward(
        &self,
        poe_data: &PoeData,
        target: &ItemState,
        context: &CraftingContext,
    ) -> Vec<(ItemState, f64)> {
        BACKWARD_CALLS.fetch_add(1, AtomicOrdering::Relaxed);
        let base_item = poe_data.base_item(target.base_item_id);

        let edges = match self {
            Currency::OrbOfTransmutation
            | Currency::GreaterOrbOfTransmutation
            | Currency::PerfectOrbOfTransmutation => {
                if target.rarity != Rarity::Magic {
                    return Vec::new();
                }
                let minimum_modifier_level = self.minimum_modifier_level();
                let (prefix_cap, suffix_cap) = rarity_affix_cap(base_item, Rarity::Magic);
                target
                    .modifiers
                    .iter()
                    .enumerate()
                    .filter_map(|(index, &added)| {
                        let predecessor = without_modifier_at(target, index, Rarity::Normal);
                        let probability = addition_probability(
                            base_item,
                            &predecessor,
                            minimum_modifier_level,
                            added,
                            prefix_cap,
                            suffix_cap,
                        )?;
                        Some((predecessor, probability))
                    })
                    .collect()
            }
            Currency::OrbOfAugmentation
            | Currency::GreaterOrbOfAugmentation
            | Currency::PerfectOrbOfAugmentation => {
                if target.rarity != Rarity::Magic {
                    return Vec::new();
                }
                let minimum_modifier_level = self.minimum_modifier_level();
                let (prefix_cap, suffix_cap) = rarity_affix_cap(base_item, Rarity::Magic);
                target
                    .modifiers
                    .iter()
                    .enumerate()
                    .filter_map(|(index, &added)| {
                        let predecessor = without_modifier_at(target, index, Rarity::Magic);
                        let probability = addition_probability(
                            base_item,
                            &predecessor,
                            minimum_modifier_level,
                            added,
                            prefix_cap,
                            suffix_cap,
                        )?;
                        Some((predecessor, probability))
                    })
                    .collect()
            }
            Currency::RegalOrb | Currency::GreaterRegalOrb | Currency::PerfectRegalOrb => {
                if target.rarity != Rarity::Rare {
                    return Vec::new();
                }
                let minimum_modifier_level = self.minimum_modifier_level();
                let (prefix_cap, suffix_cap) = rarity_affix_cap(base_item, Rarity::Rare);
                target
                    .modifiers
                    .iter()
                    .enumerate()
                    .filter_map(|(index, &added)| {
                        let predecessor = without_modifier_at(target, index, Rarity::Magic);
                        let probability = addition_probability(
                            base_item,
                            &predecessor,
                            minimum_modifier_level,
                            added,
                            prefix_cap,
                            suffix_cap,
                        )?;
                        Some((predecessor, probability))
                    })
                    .collect()
            }
            Currency::ExaltedOrb | Currency::GreaterExaltedOrb | Currency::PerfectExaltedOrb => {
                if target.rarity != Rarity::Rare {
                    return Vec::new();
                }
                let minimum_modifier_level = self.minimum_modifier_level();
                let (prefix_cap, suffix_cap) = rarity_affix_cap(base_item, Rarity::Rare);
                target
                    .modifiers
                    .iter()
                    .enumerate()
                    .filter_map(|(index, &added)| {
                        let predecessor = without_modifier_at(target, index, Rarity::Rare);
                        let probability = addition_probability(
                            base_item,
                            &predecessor,
                            minimum_modifier_level,
                            added,
                            prefix_cap,
                            suffix_cap,
                        )?;
                        Some((predecessor, probability))
                    })
                    .collect()
            }
            Currency::OrbOfAnnulment => {
                if !matches!(target.rarity, Rarity::Magic | Rarity::Rare) {
                    return Vec::new();
                }
                let (prefix_cap, suffix_cap) = rarity_affix_cap(base_item, target.rarity);
                eligible_modifier_tiers(base_item, target, 0, prefix_cap, suffix_cap)
                    .into_iter()
                    .filter_map(|(_, sm)| {
                        let predecessor = with_modifier(target, sm, target.rarity);
                        let probability = annulment_removal_probability(
                            base_item,
                            &predecessor,
                            sm,
                            context.maybe_omen,
                        )?;
                        Some((predecessor, probability))
                    })
                    .collect()
            }
            Currency::ChaosOrb | Currency::GreaterChaosOrb | Currency::PerfectChaosOrb => {
                if target.rarity != Rarity::Rare {
                    return Vec::new();
                }
                let minimum_modifier_level = self.minimum_modifier_level();
                let (prefix_cap, suffix_cap) = rarity_affix_cap(base_item, Rarity::Rare);
                let mut edges = Vec::new();
                for (index, &added) in target.modifiers.iter().enumerate() {
                    let reduced = without_modifier_at(target, index, Rarity::Rare);
                    let Some(addition_probability) = addition_probability(
                        base_item,
                        &reduced,
                        minimum_modifier_level,
                        added,
                        prefix_cap,
                        suffix_cap,
                    ) else {
                        continue;
                    };

                    for (_, removed) in
                        eligible_modifier_tiers(base_item, &reduced, 0, prefix_cap, suffix_cap)
                    {
                        let predecessor = with_modifier(&reduced, removed, Rarity::Rare);
                        let removal_probability = 100.0 / predecessor.modifiers.len() as f64;
                        edges.push((
                            predecessor,
                            removal_probability * (addition_probability / 100.0),
                        ));
                    }
                }
                edges
            }
            Currency::VaalOrb => todo!(),
        };

        let edges = merge_edges_by_predecessor(edges);
        CANDIDATES_GENERATED.fetch_add(edges.len(), AtomicOrdering::Relaxed);
        edges
    }
}

/// Dedupe and add up the probability for the same states
fn merge_edges_by_predecessor(edges: Vec<(ItemState, f64)>) -> Vec<(ItemState, f64)> {
    let mut merged: HashMap<StateKey, (ItemState, f64)> = HashMap::new();
    for (state, probability) in edges {
        merged
            .entry(state.key())
            .and_modify(|(_, total)| *total += probability)
            .or_insert((state, probability));
    }
    merged.into_values().collect()
}

fn without_modifier_at(item: &ItemState, index: usize, rarity: Rarity) -> ItemState {
    let mut modifiers = item.modifiers.clone();
    modifiers.remove(index);
    ItemState {
        item_level: item.item_level,
        base_item_id: item.base_item_id,
        rarity,
        modifiers,
        sockets: item.sockets.clone(),
        probability: 0.0,
    }
}

fn with_modifier(item: &ItemState, modifier: StateModifier, rarity: Rarity) -> ItemState {
    let mut modifiers = item.modifiers.clone();
    modifiers.push(modifier);
    ItemState {
        item_level: item.item_level,
        base_item_id: item.base_item_id,
        rarity,
        modifiers,
        sockets: item.sockets.clone(),
        probability: 0.0,
    }
}

fn addition_probability(
    base_item: &BaseItem,
    predecessor: &ItemState,
    minimum_modifier_level: u8,
    added: StateModifier,
    prefix_cap: u8,
    suffix_cap: u8,
) -> Option<f64> {
    let eligible =
        eligible_modifier_tiers(base_item, predecessor, minimum_modifier_level, prefix_cap, suffix_cap);
    let total_weight: f64 = eligible.iter().map(|(w, _)| *w as f64).sum();
    if total_weight <= 0.0 {
        return None;
    }

    let weight = eligible
        .iter()
        .find(|(_, sm)| sm.modifier_id == added.modifier_id && sm.tier == added.tier)?
        .0;

    Some((weight as f64 / total_weight) * 100.0)
}

fn remove_modifier_states(item: &ItemState) -> Vec<ItemState> {
    let removal_count = item.modifiers.len();
    if removal_count == 0 {
        return Vec::new();
    }

    let probability = 100.0 / removal_count as f64;

    item.modifiers
        .iter()
        .enumerate()
        .map(|(index, _)| {
            let mut modifiers = item.modifiers.clone();
            modifiers.remove(index);
            ItemState {
                item_level: item.item_level,
                base_item_id: item.base_item_id,
                rarity: item.rarity,
                modifiers,
                sockets: item.sockets.clone(),
                probability,
            }
        })
        .collect()
}

/// The item level a modifier's tier requires - what Omen of Whittling's
/// "lowest level modifier" tooltip text refers to.
fn modifier_level(base_item: &BaseItem, sm: StateModifier) -> u8 {
    base_item
        .modifier(sm.modifier_id)
        .tiers
        .iter()
        .find(|t| t.tier == sm.tier)
        .expect("state modifier tier to exist on its definition")
        .item_level
}

/// `OrbOfAnnulment`'s removal step: uniform over all present modifiers, unless
/// `Omen::Whittling` restricts it to whichever are tied for lowest
/// `modifier_level` (ties still split evenly among themselves). Chaos Orb's
/// own removal step never consults an omen, so it stays on
/// `remove_modifier_states` instead of this function.
fn remove_modifier_states_for_annulment(
    base_item: &BaseItem,
    item: &ItemState,
    omen: Option<Omen>,
) -> Vec<ItemState> {
    let removal_count = item.modifiers.len();
    if removal_count == 0 {
        return Vec::new();
    }

    let candidate_indices: Vec<usize> = match omen {
        Some(Omen::Whittling) => {
            let min_level = item
                .modifiers
                .iter()
                .map(|m| modifier_level(base_item, *m))
                .min()
                .unwrap();
            item.modifiers
                .iter()
                .enumerate()
                .filter(|(_, m)| modifier_level(base_item, **m) == min_level)
                .map(|(index, _)| index)
                .collect()
        }
        None => (0..removal_count).collect(),
    };

    let probability = 100.0 / candidate_indices.len() as f64;

    candidate_indices
        .iter()
        .map(|&index| {
            let mut modifiers = item.modifiers.clone();
            modifiers.remove(index);
            ItemState {
                item_level: item.item_level,
                base_item_id: item.base_item_id,
                rarity: item.rarity,
                modifiers,
                sockets: item.sockets.clone(),
                probability,
            }
        })
        .collect()
}

/// The probability that `OrbOfAnnulment` removed `removed` specifically, given
/// it was applied to `predecessor` (which already includes `removed`).
/// Mirrors `remove_modifier_states_for_annulment`'s candidate selection so
/// `backward` stays consistent with `forward`. Returns `None` when `removed`
/// could never have been the one stripped under `omen` (e.g. Whittling with a
/// higher level than some other modifier present) - such a predecessor must
/// be excluded, not given a zero-but-present edge.
fn annulment_removal_probability(
    base_item: &BaseItem,
    predecessor: &ItemState,
    removed: StateModifier,
    omen: Option<Omen>,
) -> Option<f64> {
    match omen {
        None => Some(100.0 / predecessor.modifiers.len() as f64),
        Some(Omen::Whittling) => {
            let min_level = predecessor
                .modifiers
                .iter()
                .map(|m| modifier_level(base_item, *m))
                .min()
                .unwrap();
            if modifier_level(base_item, removed) != min_level {
                return None;
            }
            let tied_count = predecessor
                .modifiers
                .iter()
                .filter(|m| modifier_level(base_item, **m) == min_level)
                .count();
            Some(100.0 / tied_count as f64)
        }
    }
}

/// Finds every legal (weighting, modifier+tier)
fn eligible_modifier_tiers(
    base_item: &BaseItem,
    item: &ItemState,
    minimum_modifier_level: u8,
    prefix_cap: u8,
    suffix_cap: u8,
) -> Vec<(u16, StateModifier)> {
    let (prefix_count, suffix_count) = item.prefix_suffix_count(base_item);

    let forbidden_families: HashSet<_> = item
        .modifiers
        .iter()
        .flat_map(|ms| base_item.modifier(ms.modifier_id).modifier_families.iter())
        .collect();

    base_item
        .modifier_definitions
        .iter()
        .filter(|md| {
            matches!(md.modifier_type, ModifierType::Base)
                && matches!(md.affix, Affix::Prefix | Affix::Suffix)
        })
        .flat_map(|md| {
            let mut eligible_tiers: Vec<_> = md
                .tiers
                .iter()
                .filter(|t| {
                    t.item_level >= minimum_modifier_level && t.item_level <= item.item_level
                })
                .collect();

            // Keep at least one tier per modifier family: if all tiers were
            // filtered out, fall back to the highest available tier
            if eligible_tiers.is_empty() {
                if let Some(fallback) = md
                    .tiers
                    .iter()
                    .filter(|t| t.item_level <= item.item_level)
                    .min_by_key(|t| t.tier)
                {
                    eligible_tiers = vec![fallback];
                }
            }

            eligible_tiers.into_iter().map(move |t| (md, t))
        })
        .filter_map(|(md, t)| {
            if matches!(md.affix, Affix::Prefix) && prefix_count >= prefix_cap
                || matches!(md.affix, Affix::Suffix) && suffix_count >= suffix_cap
            {
                return None;
            }

            if md
                .modifier_families
                .iter()
                .any(|mf| forbidden_families.contains(mf))
            {
                return None;
            }

            Some((
                t.weighting,
                StateModifier {
                    modifier_id: md.id,
                    tier: t.tier,
                },
            ))
        })
        .collect()
}

fn add_modifier_states(
    base_item: &BaseItem,
    item: &ItemState,
    minimum_modifier_level: u8,
    result_rarity: Rarity,
    prefix_cap: u8,
    suffix_cap: u8,
) -> Vec<ItemState> {
    let possible_modifiers =
        eligible_modifier_tiers(base_item, item, minimum_modifier_level, prefix_cap, suffix_cap);

    let total_weight: f64 = possible_modifiers.iter().map(|pm| pm.0 as f64).sum();
    if total_weight <= 0.0 {
        return Vec::new();
    }

    possible_modifiers
        .iter()
        .map(|pm| {
            let mut modifiers = item.modifiers.clone();
            modifiers.push(pm.1);
            ItemState {
                item_level: item.item_level,
                base_item_id: item.base_item_id,
                rarity: result_rarity,
                modifiers,
                sockets: item.sockets.clone(),
                probability: (pm.0 as f64 / total_weight) * 100f64,
            }
        })
        .collect()
}

// Context of one crafting action
#[derive(Default)]
pub struct CraftingContext {
    maybe_omen: Option<Omen>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Omen {
    /// Your next Orb of Annulment removes the lowest level modifier instead
    /// of a random one (ties still split randomly). Only consulted by
    /// `Currency::OrbOfAnnulment` - every other currency ignores it.
    Whittling,
}

#[derive(Debug, Clone, Copy)]
pub struct StateModifier {
    pub modifier_id: ModifierId,
    pub tier: u8,
}

#[derive(Debug, Clone)]
pub struct ItemState {
    pub item_level: u8,
    pub base_item_id: BaseItemId,
    pub rarity: Rarity,
    pub modifiers: Vec<StateModifier>,
    pub sockets: Vec<Option<Socketable>>,
    pub probability: f64,
}

impl ItemState {
    pub fn prefix_suffix_count(&self, base_item: &BaseItem) -> (u8, u8) {
        self.modifiers.iter().fold((0, 0), |acc, m| {
            let md = base_item.modifier(m.modifier_id);
            if matches!(md.affix, Affix::Prefix) {
                return (acc.0 + 1, acc.1);
            } else if matches!(md.affix, Affix::Suffix) {
                return (acc.0, acc.1 + 1);
            }

            acc
        })
    }

    pub fn key(&self) -> StateKey {
        let count = self.modifiers.len();
        assert!(
            count <= MAX_STATE_MODIFIERS,
            "ItemState has more modifiers than StateKey can represent"
        );

        let mut modifiers = [StateKey::PADDING; MAX_STATE_MODIFIERS];
        for (slot, m) in modifiers.iter_mut().zip(self.modifiers.iter()) {
            *slot = (m.modifier_id, m.tier);
        }
        modifiers[..count].sort_unstable();

        StateKey {
            base_item_id: self.base_item_id,
            item_level: self.item_level,
            rarity: self.rarity,
            modifier_count: count as u8,
            modifiers,
        }
    }
}

/// One modifier that a `CraftingGoal` requires to be present. Satisfied by
/// any tier at least as good as `max_tier` (tier 1 is always the best tier -
/// see `modifier_level`/`ModifierTier.tier`), leaving every other modifier
/// slot unconstrained.
#[derive(Debug, Clone, Copy)]
pub struct ModifierRequirement {
    pub modifier_id: ModifierId,
    pub max_tier: u8,
}

/// A target for `find_loop_cost`: "has all of these modifiers, at least this
/// good, in any slots" - unlike an exact `ItemState` target, this doesn't
/// care which other modifiers (if any) the item also carries. This is what
/// makes it the right target for a retry loop ("spam Chaos until I have
/// these 3 mods") instead of `find_optimal_path`'s single exact state.
#[derive(Debug, Clone)]
pub struct CraftingGoal {
    pub requirements: Vec<ModifierRequirement>,
}

impl CraftingGoal {
    pub fn is_satisfied(&self, item: &ItemState) -> bool {
        self.requirements.iter().all(|req| {
            item.modifiers
                .iter()
                .any(|m| m.modifier_id == req.modifier_id && m.tier <= req.max_tier)
        })
    }
}

const MAX_STATE_MODIFIERS: usize = 6;

#[derive(PartialEq, Eq, Hash, Clone, Copy, Debug)]
pub struct StateKey {
    base_item_id: BaseItemId,
    item_level: u8,
    rarity: Rarity,
    modifier_count: u8,
    modifiers: [(ModifierId, u8); MAX_STATE_MODIFIERS],
}

impl StateKey {
    // reserved
    const PADDING: (ModifierId, u8) = (ModifierId(u16::MAX), u8::MAX);
}

const MAX_EXPLORED_STATES: usize = 500_000;

const SEARCHABLE_CURRENCIES: [Currency; 16] = [
    Currency::OrbOfTransmutation,
    Currency::GreaterOrbOfTransmutation,
    Currency::PerfectOrbOfTransmutation,
    Currency::OrbOfAugmentation,
    Currency::GreaterOrbOfAugmentation,
    Currency::PerfectOrbOfAugmentation,
    Currency::RegalOrb,
    Currency::GreaterRegalOrb,
    Currency::PerfectRegalOrb,
    Currency::ExaltedOrb,
    Currency::GreaterExaltedOrb,
    Currency::PerfectExaltedOrb,
    Currency::ChaosOrb,
    Currency::GreaterChaosOrb,
    Currency::PerfectChaosOrb,
    Currency::OrbOfAnnulment,
];

// `SEARCHABLE_CURRENCIES` split so the two halves carry roughly even work:
// the Chaos variants' `backward` is the one with genuinely combinatorial
// cost (remove-then-readd over every modifier slot) - the rest are either
// single-loop or an instant no-op for a mismatched rarity.
const CHAOS_CURRENCIES: [Currency; 3] = [
    Currency::ChaosOrb,
    Currency::GreaterChaosOrb,
    Currency::PerfectChaosOrb,
];
const REST_CURRENCIES: [Currency; 13] = [
    Currency::OrbOfTransmutation,
    Currency::GreaterOrbOfTransmutation,
    Currency::PerfectOrbOfTransmutation,
    Currency::OrbOfAugmentation,
    Currency::GreaterOrbOfAugmentation,
    Currency::PerfectOrbOfAugmentation,
    Currency::RegalOrb,
    Currency::GreaterRegalOrb,
    Currency::PerfectRegalOrb,
    Currency::ExaltedOrb,
    Currency::GreaterExaltedOrb,
    Currency::PerfectExaltedOrb,
    Currency::OrbOfAnnulment,
];

/// Min-heap entry for Dijkstra over `-ln(probability)` "distance". Every edge
/// probability is in `(0, 1]`, so every distance is non-negative - a
/// probability-maximizing path is exactly a shortest `-ln` path, and standard
/// Dijkstra handles the cycles `OrbOfAnnulment`/Chaos introduce (unlike a plain
/// memoized recursion, which would recurse forever around them).
struct MinHeapEntry {
    /// `f = g + h` (see `Frontier`) - used only for heap ordering. The
    /// authoritative `g` lives in `SearchRecord::distance`.
    priority: f64,
    key: StateKey,
}

impl PartialEq for MinHeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.priority == other.priority
    }
}
impl Eq for MinHeapEntry {}
impl PartialOrd for MinHeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for MinHeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reversed so `BinaryHeap` (a max-heap) pops the smallest priority first.
        other
            .priority
            .partial_cmp(&self.priority)
            .unwrap_or(Ordering::Equal)
    }
}

/// One directional Dijkstra search: distance, state, and finalization status
/// per state, consolidated into a single map lookup instead of three parallel
/// `distance`/`nodes`/`visited` collections.
/// Admissible A* heuristic: the minimum possible remaining `-ln(probability)`
/// cost to shrink from `current_count` modifiers down to `goal_count`.
///
/// `OrbOfAnnulment` is the *only* currency that reduces modifier count, and its
/// removal probability is always exactly `1/count` (uniform over whatever is
/// present) - deterministic, not just bounded. So if `current_count >
/// goal_count`, any valid path needs at least `current_count - goal_count`
/// annulments, and since `ln` is increasing, wandering to an even higher count
/// first (e.g. via more Annulment/Chaos detours) before coming back down only
/// makes those terms larger. A direct monotonic descent through
/// `current_count, current_count-1, ..., goal_count+1` is therefore provably
/// the cheapest possible sequence of the removals alone, which is why this is
/// a valid lower bound on the true remaining cost (which may need more, for
/// other operations to land on the exact right modifiers) - not just a guess.
///
/// Not proven *consistent* (a specific single weighted modifier can
/// legitimately dominate its tier's eligible pool), so the search
/// supports reopening closed states rather than assuming monotonic pops.
fn modifier_count_lower_bound(current_count: u8, goal_count: u8) -> f64 {
    if current_count <= goal_count {
        return 0.0;
    }
    ((goal_count + 1)..=current_count)
        .map(|count| (count as f64).ln())
        .sum()
}

struct SearchRecord {
    state: ItemState,
    /// `g`: the actual accumulated `-ln(probability)` cost from `target`.
    distance: f64,
    /// Currency + the key of the state this one leads to (one step closer to
    /// `target`), for path reconstruction. `None` only for `target` itself.
    via: Option<(Currency, StateKey)>,
    /// Whether this state has been expanded at least once. Not a permanent
    /// "closed" gate: `relax` clears it again if a cheaper `distance` is later
    /// found, so a state can be re-expanded (required for correctness since
    /// the heuristic isn't proven consistent).
    finalized: bool,
}

/// A* search frontier, searching backward from `target` via `backward()`
/// toward `start`. Priority-queue order is `f = g + h`; `g` (the authoritative
/// accumulated cost) lives in `SearchRecord::distance`.
struct Frontier {
    records: HashMap<StateKey, SearchRecord>,
    heap: BinaryHeap<MinHeapEntry>,
    /// `start`'s modifier count - the heuristic's target for "how many more
    /// modifiers still need shedding".
    goal_count: u8,
}

impl Frontier {
    fn new(root_key: StateKey, root_state: ItemState, goal_count: u8) -> Self {
        let mut records = HashMap::new();
        records.insert(
            root_key,
            SearchRecord {
                state: root_state,
                distance: 0.0,
                via: None,
                finalized: false,
            },
        );
        let mut heap = BinaryHeap::new();
        heap.push(MinHeapEntry {
            priority: 0.0,
            key: root_key,
        });
        Frontier {
            records,
            heap,
            goal_count,
        }
    }

    /// Pops the next unfinalized state and finalizes it, returning its
    /// authoritative (current-best) `g` - never the possibly-stale value the
    /// popped heap entry was pushed with.
    fn pop_finalize(&mut self) -> Option<(StateKey, f64)> {
        while let Some(MinHeapEntry { key, .. }) = self.heap.pop() {
            let record = self.records.get_mut(&key).unwrap();
            if record.finalized {
                continue;
            }
            record.finalized = true;
            return Some((key, record.distance));
        }
        None
    }

    fn state_of(&self, key: &StateKey) -> &ItemState {
        &self.records.get(key).unwrap().state
    }

    fn via_of(&self, key: &StateKey) -> Option<(Currency, StateKey)> {
        self.records.get(key).and_then(|r| r.via)
    }

    /// Expands `key` via `edges` (computed by the caller from a borrow of
    /// `key`'s own state, scoped to end before this call so relaxation below
    /// can mutate `self.records` freely - no state clone needed) and relaxes
    /// every resulting neighbor, reopening it if this improves its `g` even
    /// when it was already finalized.
    fn relax_all(&mut self, key: StateKey, distance: f64, edges: Vec<(Currency, ItemState, f64)>) {
        for (currency, neighbor_state, edge_probability) in edges {
            if edge_probability <= 0.0 {
                continue;
            }

            let candidate_distance = distance + -(edge_probability / 100.0).ln();
            let neighbor_key = neighbor_state.key();
            let improves = self
                .records
                .get(&neighbor_key)
                .is_none_or(|existing| candidate_distance < existing.distance);

            if improves {
                let heuristic = modifier_count_lower_bound(
                    neighbor_state.modifiers.len() as u8,
                    self.goal_count,
                );
                self.records.insert(
                    neighbor_key,
                    SearchRecord {
                        state: neighbor_state,
                        distance: candidate_distance,
                        via: Some((currency, key)),
                        finalized: false,
                    },
                );
                self.heap.push(MinHeapEntry {
                    priority: candidate_distance + heuristic,
                    key: neighbor_key,
                });
            }
        }
    }
}

/// Outcome of a path search. Distinguished explicitly so a time-boxed or
/// budget-limited search can never be mistaken for a proven-optimal one.
#[derive(Debug)]
pub enum PathSearchResult {
    /// No modifier-count budget was applied and the search completed - this
    /// is the provably most-likely path, not an approximation.
    Optimal {
        probability: f64,
        path: Vec<(Currency, ItemState)>,
    },
    /// A modifier-count budget was applied (see `find_bounded_path`): this is
    /// the best path found *within that budget*. A better path may exist that
    /// briefly carries more than `extra_modifier_budget` modifiers beyond
    /// `max(start, target)`'s count - this result does not rule that out.
    Bounded {
        probability: f64,
        path: Vec<(Currency, ItemState)>,
        extra_modifier_budget: u8,
    },
    /// The search frontier was exhausted (every state reachable under the
    /// active budget, if any, was visited) without ever reaching `start`. In
    /// exact mode this proves `target` is unreachable from `start`; in
    /// bounded mode it proves only that no path exists *within the budget*.
    NoPathFound,
    /// `MAX_EXPLORED_STATES` was hit before the search could resolve either
    /// way - not a proof of anything, just that this search gave up.
    SearchLimitReached,
}

/// Finds the currency sequence most likely to turn `start` into exactly
/// `target`, across every currency in `SEARCHABLE_CURRENCIES`, with no bound
/// on how many modifiers an intermediate state may carry (beyond the game's
/// own 3-prefix/3-suffix cap). Provably optimal if it returns
/// `PathSearchResult::Optimal` or `PathSearchResult::NoPathFound` - see
/// `find_bounded_path` for a version that trades that guarantee for
/// predictable runtime on targets where `OrbOfAnnulment`/Chaos make the exact
/// search impractically slow.
pub fn find_optimal_path(
    poe_data: &PoeData,
    start: &ItemState,
    target: &ItemState,
) -> PathSearchResult {
    search(poe_data, start, target, None)
}

/// Like `find_optimal_path`, but intermediate states are not allowed to carry
/// more than `max(start, target)`'s modifier count plus `extra_modifier_budget`
/// - e.g. `extra_modifier_budget: 1` allows "roll one extra modifier, then
/// prune the wrong one away" but not "roll three extra and prune twice".
///
/// This exists because `OrbOfAnnulment` and Chaos can make the *exact* search
/// explore a combinatorial number of modifier-count-increasing detours before
/// it can be sure none of them beats the real answer (their individual edges
/// are cheap and highly branching, even though the heuristic `find_optimal_path`
/// uses already penalizes wandering upward - see `modifier_count_lower_bound`).
/// Bounding the budget directly caps that branching at its source, trading the
/// optimality guarantee for a search that finishes in predictable time
/// regardless of how rich the base item's modifier pool is.
pub fn find_bounded_path(
    poe_data: &PoeData,
    start: &ItemState,
    target: &ItemState,
    extra_modifier_budget: u8,
) -> PathSearchResult {
    search(poe_data, start, target, Some(extra_modifier_budget))
}

fn search(
    poe_data: &PoeData,
    start: &ItemState,
    target: &ItemState,
    extra_modifier_budget: Option<u8>,
) -> PathSearchResult {
    let context = CraftingContext::default();
    let start_key = start.key();
    let target_key = target.key();

    let finish = |probability: f64, path: Vec<(Currency, ItemState)>| match extra_modifier_budget {
        None => PathSearchResult::Optimal { probability, path },
        Some(extra_modifier_budget) => PathSearchResult::Bounded {
            probability,
            path,
            extra_modifier_budget,
        },
    };

    if start_key == target_key {
        return finish(1.0, Vec::new());
    }

    let max_modifier_count = extra_modifier_budget
        .map(|budget| start.modifiers.len().max(target.modifiers.len()) as u8 + budget);

    let mut frontier = Frontier::new(target_key, target.clone(), start.modifiers.len() as u8);
    let mut explored: usize = 0;

    let best_distance = loop {
        let Some((key, distance)) = frontier.pop_finalize() else {
            return PathSearchResult::NoPathFound;
        };
        if key == start_key {
            break distance;
        }

        explored += 1;
        STATES_EXPLORED.fetch_add(1, AtomicOrdering::Relaxed);
        HEAP_PEAK.fetch_max(frontier.heap.len(), AtomicOrdering::Relaxed);
        RECORDS_PEAK.fetch_max(frontier.records.len(), AtomicOrdering::Relaxed);
        if explored > MAX_EXPLORED_STATES {
            return PathSearchResult::SearchLimitReached;
        }

        let compute_edges = |currencies: &[Currency]| -> Vec<(Currency, ItemState, f64)> {
            currencies
                .iter()
                .flat_map(|&currency| {
                    currency
                        .backward(poe_data, frontier.state_of(&key), &context)
                        .into_iter()
                        .filter(|(s, _)| {
                            max_modifier_count.is_none_or(|cap| s.modifiers.len() as u8 <= cap)
                        })
                        .map(move |(s, p)| (currency, s, p))
                })
                .collect()
        };
        // `rayon::join` runs the first closure on this thread and only hands
        // the second one to another thread if one is actually idle and
        // steals it - otherwise both just run here with no synchronization
        // cost. `CHAOS_CURRENCIES`/`REST_CURRENCIES` are split so each side
        // carries roughly the same amount of work (Chaos's remove-then-readd
        // `backward` is the one genuinely combinatorial case; every other
        // currency is a single loop or an instant no-op for a mismatched
        // rarity) - an even split by item count left one side doing nearly
        // all the work for Rare states, which made this slower, not faster.
        let (mut edges, mut rest) =
            rayon::join(|| compute_edges(&CHAOS_CURRENCIES), || compute_edges(&REST_CURRENCIES));
        edges.append(&mut rest);
        frontier.relax_all(key, distance, edges);
    };

    let probability = (-best_distance).exp();

    let mut path = Vec::new();
    let mut current = start_key;
    while current != target_key {
        let (currency, next_key) = frontier
            .via_of(&current)
            .expect("reachable state must have a `via`");
        path.push((currency, frontier.state_of(&next_key).clone()));
        current = next_key;
    }

    finish(probability, path)
}

/// One repeatable action in a crafting loop - a currency, optionally paired
/// with the omen that modifies it (currently only `Omen::Whittling` on
/// `Currency::OrbOfAnnulment` means anything; pairing it with any other
/// currency is legal but simply has no effect, matching `forward`/`backward`
/// themselves).
#[derive(Debug, Clone, Copy)]
pub struct LoopAction {
    pub currency: Currency,
    pub omen: Option<Omen>,
}

/// Outcome of `find_loop_cost`.
#[derive(Debug)]
pub enum LoopSearchResult {
    /// The expected number of applications of each `actions[i]`, playing
    /// whichever action minimizes expected remaining applications at every
    /// state reached along the way, plus one concrete currency sequence
    /// illustrating that policy: `representative_path` walks it forward from
    /// `start` once, assuming every roll lands on its best possible outcome
    /// (see `reconstruct_representative_path`). It's empty iff `start`
    /// already satisfies `goal`. A real attempt can still need retries this
    /// path doesn't show - `expected_action_counts` is the real answer to
    /// "how much will this cost", this is just "what does it look like".
    Converged {
        expected_action_counts: Vec<f64>,
        representative_path: Vec<(LoopAction, ItemState)>,
    },
    /// No policy over `actions` reaches a state satisfying `goal` from
    /// `start` with probability 1 - proven exactly, not by a heuristic
    /// cutoff. Two distinct proofs land here: either no discovered state
    /// satisfies `goal` at all (plain reachability - every discovered state
    /// is, by construction, reached via a recorded chain of edges from
    /// `start`), or the value-iteration below converges to a literal
    /// infinite cost at `start` (which only happens when every action from
    /// `start` has a positive-probability successor that is itself
    /// unrecoverable - i.e. a probabilistic "trap" exists that blind
    /// repetition can never escape, such as "Exalt slam with no way to
    /// remove a wrong mod" once the affix slots it needs are already full of
    /// the wrong ones).
    GoalUnreachable,
    /// The state-exploration cap (`MAX_LOOP_STATES`) or the value-iteration
    /// pass cap (`MAX_LOOP_VALUE_ITERATIONS`) was hit before the values
    /// settled - a real but very-low-probability loop can need many passes
    /// to converge numerically; this says the budget ran out, not that no
    /// finite answer exists.
    SearchLimitReached,
}

const MAX_LOOP_STATES: usize = 100_000;
const MAX_LOOP_VALUE_ITERATIONS: usize = 20_000;
const LOOP_VALUE_ITERATION_EPSILON: f64 = 1e-9;

/// One state discovered while exploring a crafting loop: the item itself,
/// whether it already satisfies the goal (and so is absorbing - no outgoing
/// edges are computed for it), and, for every action in `actions` (same
/// index), the successor states `Currency::forward` reports along with each
/// one's probability as a fraction (not a percentage).
struct LoopState {
    item: ItemState,
    is_goal: bool,
    edges: Vec<Vec<(StateKey, f64)>>,
}

/// Finds the expected number of applications of each of `actions` needed to
/// turn `start` into a state satisfying `goal`, playing whichever action
/// minimizes expected remaining applications at every state reached along
/// the way (a finite-state stochastic shortest path / MDP solve) - this is
/// the generalization of both "spam Chaos Orb until these mods show up" (the
/// single-action case) and "Exalt, keep it if it helps, otherwise
/// Omen of Whittling + Annulment it away and try again" (the two-action
/// case, where the solved policy is exactly that reactive rule because it's
/// whichever action has lower expected remaining cost from that state).
///
/// Unlike `find_optimal_path`, which finds the single most likely sequence
/// to one *exact* target state, this targets a `CraftingGoal` predicate (a
/// state satisfies it regardless of what else it carries) and reports
/// *expected cost under retry*, not *probability of one attempt* - the two
/// are genuinely different objectives, not approximations of each other.
pub fn find_loop_cost(
    poe_data: &PoeData,
    start: &ItemState,
    goal: &CraftingGoal,
    actions: &[LoopAction],
) -> LoopSearchResult {
    if goal.is_satisfied(start) {
        return LoopSearchResult::Converged {
            expected_action_counts: vec![0.0; actions.len()],
            representative_path: Vec::new(),
        };
    }

    let start_key = start.key();
    let mut discovered: HashMap<StateKey, LoopState> = HashMap::new();
    discovered.insert(
        start_key,
        LoopState {
            item: start.clone(),
            is_goal: false,
            edges: Vec::new(),
        },
    );
    let mut frontier = vec![start_key];

    while let Some(key) = frontier.pop() {
        let item = discovered[&key].item.clone();

        let mut edges: Vec<Vec<(StateKey, f64)>> = Vec::with_capacity(actions.len());
        for action in actions {
            let context = CraftingContext {
                maybe_omen: action.omen,
            };
            let successors = action.currency.forward(poe_data, &item, &context);

            let mut action_edges = Vec::with_capacity(successors.len());
            for successor in successors {
                let successor_key = successor.key();
                action_edges.push((successor_key, successor.probability / 100.0));

                if !discovered.contains_key(&successor_key) {
                    if discovered.len() >= MAX_LOOP_STATES {
                        return LoopSearchResult::SearchLimitReached;
                    }
                    let is_goal = goal.is_satisfied(&successor);
                    discovered.insert(
                        successor_key,
                        LoopState {
                            item: successor,
                            is_goal,
                            edges: Vec::new(),
                        },
                    );
                    if !is_goal {
                        frontier.push(successor_key);
                    }
                }
            }
            edges.push(action_edges);
        }

        discovered.get_mut(&key).unwrap().edges = edges;
    }

    if !discovered.values().any(|s| s.is_goal) {
        return LoopSearchResult::GoalUnreachable;
    }

    let order: Vec<StateKey> = discovered
        .keys()
        .copied()
        .filter(|key| !discovered[key].is_goal)
        .collect();

    // Bellman optimality: V[goal] = 0, V[s] = min_a (1 + sum_s' P(s'|s,a) V[s']).
    let mut values: HashMap<StateKey, f64> = discovered.keys().map(|&key| (key, 0.0)).collect();
    let mut value_iteration_converged = false;
    for _ in 0..MAX_LOOP_VALUE_ITERATIONS {
        let mut max_delta = 0.0f64;
        for &key in &order {
            let best = discovered[&key]
                .edges
                .iter()
                .filter(|action_edges| !action_edges.is_empty())
                .map(|action_edges| {
                    1.0 + action_edges
                        .iter()
                        .map(|(succ, p)| p * values[succ])
                        .sum::<f64>()
                })
                .fold(f64::INFINITY, f64::min);

            let old_value = values[&key];
            // `(new - old).abs()` is NaN once both sides are infinite (a
            // state that was already proven unrecoverable stays that way) -
            // `f64::max` ignores NaN operands, so this correctly reads as
            // "no change" rather than spuriously blocking convergence.
            max_delta = max_delta.max((best - old_value).abs());
            values.insert(key, best);
        }
        if max_delta < LOOP_VALUE_ITERATION_EPSILON {
            value_iteration_converged = true;
            break;
        }
    }
    if !value_iteration_converged {
        return LoopSearchResult::SearchLimitReached;
    }
    // An infinite value is not a numerical artifact here - `1.0 + p * inf`
    // only ever stays infinite, so `values[&start_key]` converges to
    // infinity exactly when every action from `start` has a positive-
    // probability successor that itself can never (under any policy) reach
    // `goal`. That's a precise proof that no policy achieves probability-1
    // eventual success, not a heuristic cutoff - so it's reported the same
    // way as the cheaper "no goal state exists at all" check above.
    if values[&start_key].is_infinite() {
        return LoopSearchResult::GoalUnreachable;
    }

    // Greedy policy implied by the converged values: the action achieving
    // the min at each state. Left unset for genuine dead ends (no action has
    // any edges) - those cannot lie on `start`'s optimal path, since `start`
    // was already proven to have a finite value above.
    let mut policy: HashMap<StateKey, usize> = HashMap::new();
    for &key in &order {
        let mut best_cost = f64::INFINITY;
        let mut best_action = None;
        for (action_index, action_edges) in discovered[&key].edges.iter().enumerate() {
            if action_edges.is_empty() {
                continue;
            }
            let candidate = 1.0
                + action_edges
                    .iter()
                    .map(|(succ, p)| p * values[succ])
                    .sum::<f64>();
            if candidate < best_cost {
                best_cost = candidate;
                best_action = Some(action_index);
            }
        }
        if let Some(action_index) = best_action {
            policy.insert(key, action_index);
        }
    }

    let representative_path =
        reconstruct_representative_path(&discovered, &values, &policy, actions, start_key);

    // Expected visitation counts per action under the now-fixed policy:
    // Count[goal] = 0, Count[s] = e_{policy[s]} + sum_s' P(s'|s,policy[s]) Count[s'].
    let mut counts: HashMap<StateKey, Vec<f64>> = discovered
        .keys()
        .map(|&key| (key, vec![0.0; actions.len()]))
        .collect();
    for _ in 0..MAX_LOOP_VALUE_ITERATIONS {
        let mut max_delta = 0.0f64;
        for &key in &order {
            let Some(&action_index) = policy.get(&key) else {
                continue;
            };
            let action_edges = &discovered[&key].edges[action_index];

            let mut new_counts = vec![0.0; actions.len()];
            new_counts[action_index] = 1.0;
            for (succ, p) in action_edges {
                let succ_counts = &counts[succ];
                for (total, &succ_count) in new_counts.iter_mut().zip(succ_counts) {
                    *total += p * succ_count;
                }
            }

            let old_counts = &counts[&key];
            let delta = new_counts
                .iter()
                .zip(old_counts)
                .fold(0.0, |acc: f64, (a, b)| acc.max((a - b).abs()));
            max_delta = max_delta.max(delta);
            counts.insert(key, new_counts);
        }
        if max_delta < LOOP_VALUE_ITERATION_EPSILON {
            return LoopSearchResult::Converged {
                expected_action_counts: counts[&start_key].clone(),
                representative_path,
            };
        }
    }

    LoopSearchResult::SearchLimitReached
}

/// Walks the converged greedy `policy` forward from `start_key` once,
/// picking at each state the on-policy action and then whichever of its
/// successors has the lowest remaining expected cost (`values`) - i.e. the
/// outcome as if every roll landed the best possible way.
///
/// This always terminates without needing a step cap or a visited-state
/// check: from the Bellman equation `find_loop_cost` already solved,
/// `V[s] = 1 + sum_s' P(s'|s,a) V[s']`, so the weighted average
/// `sum_s' P(s'|s,a) V[s']` equals `V[s] - 1 < V[s]` - a weighted average
/// below `V[s]` means at least one successor must itself have
/// `V[s'] < V[s]`. Picking that minimum-value successor every step strictly
/// decreases `V` along the walk, so it can never revisit a state and must
/// reach a (zero-value) goal state within `discovered.len()` steps.
fn reconstruct_representative_path(
    discovered: &HashMap<StateKey, LoopState>,
    values: &HashMap<StateKey, f64>,
    policy: &HashMap<StateKey, usize>,
    actions: &[LoopAction],
    start_key: StateKey,
) -> Vec<(LoopAction, ItemState)> {
    let mut path = Vec::new();
    let mut current = start_key;
    while !discovered[&current].is_goal {
        let &action_index = policy.get(&current).expect(
            "a state reached from a finite-value start must itself have finite value and a policy entry",
        );
        let action_edges = &discovered[&current].edges[action_index];
        let &(next_key, _) = action_edges
            .iter()
            .min_by(|(s1, _), (s2, _)| values[s1].partial_cmp(&values[s2]).unwrap())
            .expect("on-policy action has at least one successor");
        path.push((actions[action_index], discovered[&next_key].item.clone()));
        current = next_key;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::importer::load_poe_data_cached;

    const ALL_NON_VAAL_CURRENCIES: [Currency; 16] = [
        Currency::OrbOfTransmutation,
        Currency::GreaterOrbOfTransmutation,
        Currency::PerfectOrbOfTransmutation,
        Currency::OrbOfAugmentation,
        Currency::GreaterOrbOfAugmentation,
        Currency::PerfectOrbOfAugmentation,
        Currency::RegalOrb,
        Currency::GreaterRegalOrb,
        Currency::PerfectRegalOrb,
        Currency::ExaltedOrb,
        Currency::GreaterExaltedOrb,
        Currency::PerfectExaltedOrb,
        Currency::ChaosOrb,
        Currency::GreaterChaosOrb,
        Currency::PerfectChaosOrb,
        Currency::OrbOfAnnulment,
    ];

    /// For every currency, every `backward()` edge must correspond to a real
    /// `forward()` transition with a matching probability - this is the
    /// property Phase 1's rewrite (direct probability math instead of
    /// candidate-then-reverify-via-`forward`) must preserve exactly. Checked
    /// across a spread of 0-4 modifier states so prefix/suffix caps, family
    /// exclusion, item-level floors, and tier fallback all get exercised, and
    /// states are deliberately reached through different modifier orders to
    /// confirm `StateKey` canonicalization is doing its job.
    #[test]
    fn backward_edges_match_forward_probabilities() {
        let poe_data = load_poe_data_cached("poec_data.json").expect("load poe data");
        let vile_robe = poe_data
            .base_items
            .iter()
            .find(|mbi| mbi.name == "Vile Robe")
            .unwrap();
        let context = CraftingContext::default();

        // Treated as already Rare with 0 modifiers - not a reachable in-game
        // state (Regal always adds exactly 1 modifier on the Magic->Rare
        // transition), but this test is about backward/forward duality
        // across modifier counts, not about rarity reachability, and Rare's
        // affix cap exercises the richest modifier pool.
        let empty = ItemState {
            item_level: 82,
            base_item_id: vile_robe.id,
            rarity: Rarity::Rare,
            modifiers: vec![],
            sockets: vec![],
            probability: 100.0,
        };

        // A handful of states per modifier count (0-4), built by repeatedly
        // Exalting and keeping a small, diverse sample at each depth - enough
        // to exercise every code path above without being exhaustive.
        let mut states = vec![empty];
        for _ in 0..4 {
            let mut next_depth: Vec<ItemState> = states
                .iter()
                .rev()
                .take(3)
                .flat_map(|s| Currency::ExaltedOrb.forward(&poe_data, s, &context))
                .collect();
            next_depth.truncate(6);
            states.extend(next_depth);
        }
        assert!(
            states.iter().any(|s| s.modifiers.len() >= 3),
            "sample should include some richer states, not just shallow ones"
        );

        let checked =
            check_backward_forward_consistency(&poe_data, &states, &ALL_NON_VAAL_CURRENCIES, &context);
        assert!(checked > 100, "expected substantial coverage, only checked {checked} edges");
        println!("Checked {checked} backward/forward edge pairs for consistency");

        // Omen of Whittling only changes `OrbOfAnnulment`'s removal rule, but
        // the same backward/forward duality must hold under it: every
        // backward edge it reports must be reproducible via `forward` with
        // the same omen active, at the same probability.
        let whittling_context = CraftingContext {
            maybe_omen: Some(Omen::Whittling),
        };
        let whittling_checked = check_backward_forward_consistency(
            &poe_data,
            &states,
            &[Currency::OrbOfAnnulment],
            &whittling_context,
        );
        assert!(
            whittling_checked > 20,
            "expected substantial Whittling coverage, only checked {whittling_checked} edges"
        );
        println!("Checked {whittling_checked} Whittling backward/forward edge pairs for consistency");
    }

    /// Shared body of the backward/forward duality check: for every `target`
    /// in `states` and every currency in `currencies` (under `context`), every
    /// `backward()` edge must correspond to a real `forward()` transition
    /// with a matching probability. Returns the number of edges checked.
    fn check_backward_forward_consistency(
        poe_data: &PoeData,
        states: &[ItemState],
        currencies: &[Currency],
        context: &CraftingContext,
    ) -> usize {
        let mut checked = 0;
        for target in states {
            for &currency in currencies {
                for (predecessor, edge_probability) in currency.backward(poe_data, target, context) {
                    // `forward()` can legitimately list more than one entry
                    // for the same resulting key (e.g. Chaos removing mod A
                    // then re-adding it vs. removing mod B then re-adding it
                    // can both reproduce `target`) - the real probability of
                    // landing on `target` is their sum, not just one of them.
                    let forward_states = currency.forward(poe_data, &predecessor, context);
                    let total_forward_probability: f64 = forward_states
                        .iter()
                        .filter(|s| s.key() == target.key())
                        .map(|s| s.probability)
                        .sum();
                    assert!(
                        forward_states.iter().any(|s| s.key() == target.key()),
                        "{currency:?}: backward produced a predecessor with no matching \
                         forward transition back to the {}-mod target",
                        target.modifiers.len()
                    );

                    assert!(
                        (total_forward_probability - edge_probability).abs() < 1e-9,
                        "{currency:?}: backward said {edge_probability}%, forward says {}%\n  target={target:?}\n  predecessor={predecessor:?}",
                        total_forward_probability
                    );
                    checked += 1;
                }
            }
        }
        checked
    }

    #[test]
    fn two_step_path_matches_product_of_forward_probabilities() {
        let poe_data = load_poe_data_cached("poec_data.json").expect("load poe data");
        let vile_robe = poe_data
            .base_items
            .iter()
            .find(|mbi| mbi.name == "Vile Robe")
            .unwrap();

        let start = ItemState {
            item_level: 82,
            base_item_id: vile_robe.id,
            rarity: Rarity::Normal,
            modifiers: vec![],
            sockets: vec![],
            probability: 100.0,
        };

        let context = CraftingContext::default();

        let after_transmute = Currency::OrbOfTransmutation
            .forward(&poe_data, &start, &context)
            .into_iter()
            .next()
            .expect("transmutation should produce at least one state");
        let p1 = after_transmute.probability;

        let after_augment = Currency::OrbOfAugmentation
            .forward(&poe_data, &after_transmute, &context)
            .into_iter()
            .next()
            .expect("augmentation should produce at least one state");
        let p2 = after_augment.probability;

        let expected = (p1 / 100.0) * (p2 / 100.0);

        // Budget 0 (no modifier-count wandering allowed beyond max(start,
        // target)'s count) keeps this fast while still covering the direct
        // 2-step path, since it never exceeds 2 modifiers.
        let PathSearchResult::Bounded {
            probability: found_probability,
            path,
            ..
        } = find_bounded_path(&poe_data, &start, &after_augment, 0)
        else {
            panic!("expected a bounded result");
        };

        assert_eq!(path.len(), 2);
        assert!(
            found_probability >= expected - 1e-9,
            "found path ({found_probability}) should be at least as good as the hand-built one ({expected})"
        );

        // Replaying the found path from `start` must reproduce `after_augment` exactly,
        // with each step's forward() probability matching the recorded state.
        let mut replayed = start.clone();
        for (currency, expected_state) in &path {
            replayed = currency
                .forward(&poe_data, &replayed, &context)
                .into_iter()
                .find(|s| s.key() == expected_state.key())
                .expect("recorded path step must be reproducible via forward()");
        }
        assert_eq!(replayed.key(), after_augment.key());
    }

    #[test]
    #[ignore = "manual benchmark, run with `cargo test --release -- --ignored --nocapture`"]
    fn benchmark_chaos_backward_single_call() {
        let poe_data = load_poe_data_cached("poec_data.json").expect("load poe data");
        let vile_robe = poe_data
            .base_items
            .iter()
            .find(|mbi| mbi.name == "Vile Robe")
            .unwrap();
        let context = CraftingContext::default();

        let start = ItemState {
            item_level: 82,
            base_item_id: vile_robe.id,
            rarity: Rarity::Normal,
            modifiers: vec![],
            sockets: vec![],
            probability: 100.0,
        };
        let after_transmute = Currency::OrbOfTransmutation
            .forward(&poe_data, &start, &context)
            .into_iter()
            .next()
            .unwrap();
        let after_augment = Currency::OrbOfAugmentation
            .forward(&poe_data, &after_transmute, &context)
            .into_iter()
            .next()
            .unwrap();
        // ChaosOrb only applies to Rare items - Regal it up first so this
        // benchmark actually exercises ChaosOrb::backward.
        let target = Currency::RegalOrb
            .forward(&poe_data, &after_augment, &context)
            .into_iter()
            .next()
            .unwrap();

        reset_perf_counters();
        let began = std::time::Instant::now();
        let edges = Currency::ChaosOrb.backward(&poe_data, &target, &context);
        let elapsed = began.elapsed();

        println!(
            "[benchmark] ChaosOrb.backward on a {}-mod target: {} edges, {:.3}ms, forward_calls={}, candidates_generated={}",
            target.modifiers.len(),
            edges.len(),
            elapsed.as_secs_f64() * 1000.0,
            FORWARD_CALLS.load(AtomicOrdering::Relaxed),
            CANDIDATES_GENERATED.load(AtomicOrdering::Relaxed),
        );
    }

    #[test]
    #[ignore = "manual benchmark, run with `cargo test --release -- --ignored --nocapture`"]
    fn benchmark_heavy_exact_target_search() {
        let poe_data = load_poe_data_cached("poec_data.json").expect("load poe data");
        let vile_robe = poe_data
            .base_items
            .iter()
            .find(|mbi| mbi.name == "Vile Robe")
            .unwrap();
        let context = CraftingContext::default();

        let mut target = ItemState {
            item_level: 82,
            base_item_id: vile_robe.id,
            rarity: Rarity::Normal,
            modifiers: vec![],
            sockets: vec![],
            probability: 100.0,
        };
        target = Currency::OrbOfTransmutation
            .forward(&poe_data, &target, &context)
            .into_iter()
            .next()
            .unwrap();
        target = Currency::RegalOrb
            .forward(&poe_data, &target, &context)
            .into_iter()
            .next()
            .unwrap();
        for _ in 0..2 {
            target = Currency::ExaltedOrb
                .forward(&poe_data, &target, &context)
                .into_iter()
                .next()
                .unwrap();
        }
        println!("[benchmark] target has {} modifiers", target.modifiers.len());

        let start = ItemState {
            item_level: 82,
            base_item_id: vile_robe.id,
            rarity: Rarity::Normal,
            modifiers: vec![],
            sockets: vec![],
            probability: 100.0,
        };

        reset_perf_counters();
        let began = std::time::Instant::now();
        let result = find_bounded_path(&poe_data, &start, &target, 0);
        let elapsed = began.elapsed();

        println!(
            "[benchmark] bounded(+0) search: {:.1}ms, states_explored={}, outcome={:?}",
            elapsed.as_secs_f64() * 1000.0,
            STATES_EXPLORED.load(AtomicOrdering::Relaxed),
            matches!(result, PathSearchResult::Bounded { .. }),
        );
    }

    #[test]
    #[ignore = "manual benchmark, run with `cargo test --release -- --ignored --nocapture`"]
    fn benchmark_bounded_search_budgets() {
        let poe_data = load_poe_data_cached("poec_data.json").expect("load poe data");
        let vile_robe = poe_data
            .base_items
            .iter()
            .find(|mbi| mbi.name == "Vile Robe")
            .unwrap();
        let context = CraftingContext::default();

        let start = ItemState {
            item_level: 82,
            base_item_id: vile_robe.id,
            rarity: Rarity::Normal,
            modifiers: vec![],
            sockets: vec![],
            probability: 100.0,
        };
        let after_transmute = Currency::OrbOfTransmutation
            .forward(&poe_data, &start, &context)
            .into_iter()
            .next()
            .unwrap();
        let target = Currency::OrbOfAugmentation
            .forward(&poe_data, &after_transmute, &context)
            .into_iter()
            .next()
            .unwrap();

        for budget in [0u8, 1, 2] {
            reset_perf_counters();
            let began = std::time::Instant::now();
            let result = find_bounded_path(&poe_data, &start, &target, budget);
            let elapsed = began.elapsed();

            let (outcome, probability, currencies) = match &result {
                PathSearchResult::Bounded {
                    probability, path, ..
                } => (
                    "Bounded",
                    Some(*probability),
                    Some(path.iter().map(|(c, _)| format!("{c:?}")).collect::<Vec<_>>()),
                ),
                PathSearchResult::NoPathFound => ("NoPathFound", None, None),
                PathSearchResult::SearchLimitReached => ("SearchLimitReached", None, None),
                PathSearchResult::Optimal { .. } => unreachable!("find_bounded_path never returns Optimal"),
            };

            println!(
                "[benchmark] budget=+{budget}: {:.1}ms, states_explored={}, heap_peak={}, records_peak={}, outcome={outcome}, probability={probability:?}, currencies={currencies:?}",
                elapsed.as_secs_f64() * 1000.0,
                STATES_EXPLORED.load(AtomicOrdering::Relaxed),
                HEAP_PEAK.load(AtomicOrdering::Relaxed),
                RECORDS_PEAK.load(AtomicOrdering::Relaxed),
            );
        }
    }

    /// Ground-truth check for `find_loop_cost`'s single-action case: start
    /// with exactly 1 modifier (so Chaos removes it with certainty), and
    /// target a *different* modifier at any tier. Because the predecessor
    /// Chaos samples from after removal always has 0 modifiers - regardless
    /// of which one was just removed, since the forbidden-family set is
    /// computed from what remains - every attempt draws from the exact same
    /// distribution. That makes this a genuine i.i.d. geometric process, so
    /// `find_loop_cost`'s answer must equal the textbook `1/p` closed form,
    /// with `p` read directly from `forward()`'s own reported probabilities
    /// (not re-derived from weights - this test is about the solver's
    /// value-iteration math, not about `forward()`'s correctness, which
    /// `backward_edges_match_forward_probabilities` already covers).
    #[test]
    fn single_action_loop_matches_geometric_expectation() {
        let poe_data = load_poe_data_cached("poec_data.json").expect("load poe data");
        let vile_robe = poe_data
            .base_items
            .iter()
            .find(|mbi| mbi.name == "Vile Robe")
            .unwrap();
        let context = CraftingContext::default();

        let starting_md = vile_robe
            .modifier_definitions
            .iter()
            .find(|md| {
                matches!(md.modifier_type, ModifierType::Base)
                    && matches!(md.affix, Affix::Prefix)
                    && !md.tiers.is_empty()
            })
            .unwrap();
        let start = ItemState {
            item_level: 82,
            base_item_id: vile_robe.id,
            rarity: Rarity::Rare,
            modifiers: vec![StateModifier {
                modifier_id: starting_md.id,
                tier: starting_md.tiers[0].tier,
            }],
            sockets: vec![],
            probability: 100.0,
        };

        let target_md = vile_robe
            .modifier_definitions
            .iter()
            .find(|md| {
                matches!(md.modifier_type, ModifierType::Base)
                    && md.id != starting_md.id
                    && !md.tiers.is_empty()
            })
            .unwrap();
        let max_tier = target_md.tiers.iter().map(|t| t.tier).max().unwrap();
        let goal = CraftingGoal {
            requirements: vec![ModifierRequirement {
                modifier_id: target_md.id,
                max_tier,
            }],
        };

        let forward_states = Currency::ChaosOrb.forward(&poe_data, &start, &context);
        let p: f64 = forward_states
            .iter()
            .filter(|s| goal.is_satisfied(s))
            .map(|s| s.probability / 100.0)
            .sum();
        assert!(p > 0.0, "test setup should have a reachable target with positive probability");
        let expected_geometric = 1.0 / p;

        let actions = [LoopAction {
            currency: Currency::ChaosOrb,
            omen: None,
        }];
        let result = find_loop_cost(&poe_data, &start, &goal, &actions);

        let LoopSearchResult::Converged {
            expected_action_counts,
            ..
        } = result
        else {
            panic!("expected a converged result, got {result:?}");
        };
        assert!(
            (expected_action_counts[0] - expected_geometric).abs() < 1e-6,
            "find_loop_cost gave {}, geometric closed-form says {}",
            expected_action_counts[0],
            expected_geometric
        );
    }

    /// Demonstrates the central reason loops matter: blindly spamming Exalt
    /// with no way to shed a wrong modifier can permanently fill the affix
    /// slots the target needs and get stuck forever, while adding Omen of
    /// Whittling + Orb of Annulment (deterministically pruning the worst
    /// roll instead of the whole item) turns the same goal into a genuine,
    /// finite-expected-cost loop. At item level 1, Vile Robe has only 6
    /// distinct eligible suffixes - few enough that 3 "wrong" ones can
    /// plausibly fill every suffix slot before the target ever rolls.
    #[test]
    fn adding_whittling_annulment_rescues_an_unreachable_exalt_only_goal() {
        let poe_data = load_poe_data_cached("poec_data.json").expect("load poe data");
        let vile_robe = poe_data
            .base_items
            .iter()
            .find(|mbi| mbi.name == "Vile Robe")
            .unwrap();

        let item_level = 1u8;
        let empty = ItemState {
            item_level,
            base_item_id: vile_robe.id,
            rarity: Rarity::Rare,
            modifiers: vec![],
            sockets: vec![],
            probability: 100.0,
        };

        let (prefix_cap, suffix_cap) = rarity_affix_cap(vile_robe, Rarity::Rare);
        let mut distinct_suffixes: Vec<ModifierId> =
            eligible_modifier_tiers(vile_robe, &empty, 0, prefix_cap, suffix_cap)
                .into_iter()
            .filter(|(_, sm)| matches!(vile_robe.modifier(sm.modifier_id).affix, Affix::Suffix))
            .map(|(_, sm)| sm.modifier_id)
            .collect();
        distinct_suffixes.sort();
        distinct_suffixes.dedup();
        assert!(
            distinct_suffixes.len() >= 4,
            "test needs enough distinct suffixes for a dead end to be possible, found {}",
            distinct_suffixes.len()
        );

        let target_id = *distinct_suffixes.last().unwrap();
        let target_md = vile_robe.modifier(target_id);
        let max_tier = target_md.tiers.iter().map(|t| t.tier).max().unwrap();
        let goal = CraftingGoal {
            requirements: vec![ModifierRequirement {
                modifier_id: target_id,
                max_tier,
            }],
        };

        let exalt_only = [LoopAction {
            currency: Currency::ExaltedOrb,
            omen: None,
        }];
        assert!(
            matches!(
                find_loop_cost(&poe_data, &empty, &goal, &exalt_only),
                LoopSearchResult::GoalUnreachable
            ),
            "Exalt-only should be able to permanently fill the suffix slots with the wrong mods"
        );

        let exalt_and_whittling_annul = [
            LoopAction {
                currency: Currency::ExaltedOrb,
                omen: None,
            },
            LoopAction {
                currency: Currency::OrbOfAnnulment,
                omen: Some(Omen::Whittling),
            },
        ];
        let LoopSearchResult::Converged {
            expected_action_counts,
            ..
        } = find_loop_cost(&poe_data, &empty, &goal, &exalt_and_whittling_annul)
        else {
            panic!("adding Whittling + Annulment should turn this into a convergent loop");
        };
        assert!(
            expected_action_counts.iter().all(|c| c.is_finite() && *c > 0.0),
            "expected finite, positive expected counts for both actions: {expected_action_counts:?}"
        );
    }
}

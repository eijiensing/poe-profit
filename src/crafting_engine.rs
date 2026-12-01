use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

use crate::importer::{Affix, BaseItem, BaseItemId, ModifierId, ModifierType, PoeData, Socketable};

/// Instrumentation for benchmarking - not used in any behavioral logic.
pub static FORWARD_CALLS: AtomicUsize = AtomicUsize::new(0);
pub static BACKWARD_CALLS: AtomicUsize = AtomicUsize::new(0);
pub static CANDIDATES_GENERATED: AtomicUsize = AtomicUsize::new(0);

pub fn reset_perf_counters() {
    FORWARD_CALLS.store(0, AtomicOrdering::Relaxed);
    BACKWARD_CALLS.store(0, AtomicOrdering::Relaxed);
    CANDIDATES_GENERATED.store(0, AtomicOrdering::Relaxed);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Currency {
    OrbOfTransmutation,
    GreaterOrbOfTransmutation,
    PerfectOrbOfTransmutation,
    OrbOfAugmentation,
    GreaterOrbOfAugmentation,
    PerfectOrbOfAugmentation,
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
            | Currency::PerfectOrbOfTransmutation
            | Currency::OrbOfAugmentation
            | Currency::GreaterOrbOfAugmentation
            | Currency::PerfectOrbOfAugmentation
            | Currency::ExaltedOrb
            | Currency::GreaterExaltedOrb
            | Currency::PerfectExaltedOrb => {
                let base_item = poe_data.base_item(item.base_item_id);

                add_modifier_states(base_item, item, self.minimum_modifier_level())
            }
            Currency::ChaosOrb | Currency::GreaterChaosOrb | Currency::PerfectChaosOrb => {
                let base_item = poe_data.base_item(item.base_item_id);
                let minimum_modifier_level = self.minimum_modifier_level();

                let mut possible_next_states = Vec::new();
                for removed_state in remove_modifier_states(item) {
                    // Removal probabilities are percentages, while the addition
                    // probabilities from add_modifier_states are conditional percentages.
                    let removal_probability = removed_state.probability / 100.0;

                    for mut next_state in
                        add_modifier_states(base_item, &removed_state, minimum_modifier_level)
                    {
                        next_state.probability *= removal_probability;
                        possible_next_states.push(next_state);
                    }
                }

                possible_next_states
            }
            Currency::OrbOfAnnulment => remove_modifier_states(item),
            Currency::VaalOrb => todo!(),
        }
    }

    /// Returns predecessor states that could have produced `target` via this
    /// currency, each paired with the probability of that specific transition.
    ///
    /// Computes probabilities directly from `eligible_modifier_tiers` (the same
    /// function `add_modifier_states`/`forward` uses), instead of generating
    /// candidates and re-running `forward` on each one to see what sticks: for
    /// Chaos in particular, that used to mean one full `forward` call (itself
    /// ~`num_eligible` work) per candidate, i.e. `O(num_eligible^2)` - this is
    /// `O(num_eligible)` since each candidate's probability is now looked up
    /// directly instead of rediscovered by brute-force simulation.
    fn backward(
        &self,
        poe_data: &PoeData,
        target: &ItemState,
        _context: &CraftingContext,
    ) -> Vec<(ItemState, f64)> {
        BACKWARD_CALLS.fetch_add(1, AtomicOrdering::Relaxed);
        let base_item = poe_data.base_item(target.base_item_id);

        let edges = match self {
            Currency::OrbOfTransmutation
            | Currency::GreaterOrbOfTransmutation
            | Currency::PerfectOrbOfTransmutation
            | Currency::OrbOfAugmentation
            | Currency::GreaterOrbOfAugmentation
            | Currency::PerfectOrbOfAugmentation
            | Currency::ExaltedOrb
            | Currency::GreaterExaltedOrb
            | Currency::PerfectExaltedOrb => {
                let minimum_modifier_level = self.minimum_modifier_level();
                target
                    .modifiers
                    .iter()
                    .enumerate()
                    .filter_map(|(index, &added)| {
                        let predecessor = without_modifier_at(target, index);
                        let probability = addition_probability(
                            base_item,
                            &predecessor,
                            minimum_modifier_level,
                            added,
                        )?;
                        Some((predecessor, probability))
                    })
                    .collect()
            }
            Currency::OrbOfAnnulment => {
                // Predecessor = target plus one legal modifier that isn't already
                // present (the mod that was annulled away); annulment removes
                // uniformly, so the added mod's weighting is irrelevant here.
                eligible_modifier_tiers(base_item, target, 0)
                    .into_iter()
                    .map(|(_, sm)| {
                        let predecessor = with_modifier(target, sm);
                        let probability = 100.0 / predecessor.modifiers.len() as f64;
                        (predecessor, probability)
                    })
                    .collect()
            }
            Currency::ChaosOrb | Currency::GreaterChaosOrb | Currency::PerfectChaosOrb => {
                // Predecessor = target with one modifier (the one chaos added)
                // swapped out for one legal modifier (the one chaos removed).
                let minimum_modifier_level = self.minimum_modifier_level();
                let mut edges = Vec::new();
                for (index, &added) in target.modifiers.iter().enumerate() {
                    let reduced = without_modifier_at(target, index);
                    let Some(addition_probability) =
                        addition_probability(base_item, &reduced, minimum_modifier_level, added)
                    else {
                        continue;
                    };

                    for (_, removed) in eligible_modifier_tiers(base_item, &reduced, 0) {
                        let predecessor = with_modifier(&reduced, removed);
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

        CANDIDATES_GENERATED.fetch_add(edges.len(), AtomicOrdering::Relaxed);
        edges
    }
}

/// `item` with the modifier at `index` removed - the structural half of
/// inverting an "add" operation, shared by the additive-currency and Chaos
/// backward arms.
fn without_modifier_at(item: &ItemState, index: usize) -> ItemState {
    let mut modifiers = item.modifiers.clone();
    modifiers.remove(index);
    ItemState {
        item_level: item.item_level,
        base_item_id: item.base_item_id,
        modifiers,
        sockets: item.sockets.clone(),
        probability: 0.0,
    }
}

/// `item` with `modifier` appended - the structural half of inverting a
/// "remove" operation, shared by the Annulment and Chaos backward arms.
fn with_modifier(item: &ItemState, modifier: StateModifier) -> ItemState {
    let mut modifiers = item.modifiers.clone();
    modifiers.push(modifier);
    ItemState {
        item_level: item.item_level,
        base_item_id: item.base_item_id,
        modifiers,
        sockets: item.sockets.clone(),
        probability: 0.0,
    }
}

/// What `add_modifier_states` would compute as the probability of adding
/// `added` to `predecessor`, without constructing the full set of resulting
/// `ItemState`s - just the one weight and the total.
fn addition_probability(
    base_item: &BaseItem,
    predecessor: &ItemState,
    minimum_modifier_level: u8,
    added: StateModifier,
) -> Option<f64> {
    let eligible = eligible_modifier_tiers(base_item, predecessor, minimum_modifier_level);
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

/// Removes each explicit modifier once, producing one possible state per modifier.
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
                modifiers,
                sockets: item.sockets.clone(),
                probability,
            }
        })
        .collect()
}

/// Finds every (weighting, modifier+tier) pair that could legally be added to
/// `item` next - respecting the prefix/suffix cap and modifier-family exclusion,
/// and the item-level floor imposed by whichever currency is being applied.
///
/// Shared between `add_modifier_states` (forward) and the annulment/chaos
/// candidate generation in `backward`, since both need the same "what could
/// legally be here" computation, just from opposite directions.
fn eligible_modifier_tiers(
    base_item: &BaseItem,
    item: &ItemState,
    minimum_modifier_level: u8,
) -> Vec<(u16, StateModifier)> {
    let (prefix_count, suffix_count) = item.prefix_suffix_count(base_item);

    // Computed once per call instead of per-candidate: this is what made the
    // function (and everything built on it) scale quadratically with the
    // number of eligible modifiers once `backward()` started calling it
    // repeatedly per Dijkstra node.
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
            if matches!(md.affix, Affix::Prefix) && prefix_count >= 3
                || matches!(md.affix, Affix::Suffix) && suffix_count >= 3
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

/// Adds one eligible explicit modifier, producing one state per modifier tier.
fn add_modifier_states(
    base_item: &BaseItem,
    item: &ItemState,
    minimum_modifier_level: u8,
) -> Vec<ItemState> {
    let possible_modifiers = eligible_modifier_tiers(base_item, item, minimum_modifier_level);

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
                modifiers,
                sockets: item.sockets.clone(),
                probability: (pm.0 as f64 / total_weight) * 100f64,
            }
        })
        .collect()
}

pub enum CraftingAtom {
    AddModifier,
    RemoveModifier,
    RerollStatsWithinTier,
    AddImplicit,
    AddSocket,
    AddCorruptedImplicit,
    CorruptItem,
}

// Context of one crafting action
#[derive(Default)]
pub struct CraftingContext {
    maybe_omen: Option<Omen>,
}

pub enum Omen {}

#[derive(Debug, Clone, Copy)]
pub struct StateModifier {
    pub modifier_id: ModifierId,
    pub tier: u8,
}

#[derive(Debug, Clone)]
pub struct ItemState {
    pub item_level: u8,
    pub base_item_id: BaseItemId,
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

    /// Canonical, order-independent, hashable identity for this state - two
    /// `ItemState`s reached via different modifier orders but the same resulting
    /// mods/tiers compare equal here, which is what lets the backward search
    /// dedupe/memoize instead of re-exploring the same logical item repeatedly.
    ///
    /// Backed by a fixed-size array (bounded by the game's own 3-prefix/
    /// 3-suffix cap) instead of a `Vec`, so computing a key - done on every
    /// Dijkstra edge - needs no heap allocation.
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
            modifier_count: count as u8,
            modifiers,
        }
    }
}

/// The game's own prefix/suffix cap (3 each) - the most modifiers any
/// `ItemState` this engine handles can have.
const MAX_STATE_MODIFIERS: usize = 6;

#[derive(PartialEq, Eq, Hash, Clone, Copy, Debug)]
pub struct StateKey {
    base_item_id: BaseItemId,
    item_level: u8,
    modifier_count: u8,
    modifiers: [(ModifierId, u8); MAX_STATE_MODIFIERS],
}

impl StateKey {
    /// Sentinel for unused trailing slots - only ever written past
    /// `modifier_count`, so it never collides with a real `(ModifierId, tier)`.
    const PADDING: (ModifierId, u8) = (ModifierId(u16::MAX), u8::MAX);
}

/// Defensive backstop against runaway search, not a semantic bound - see the
/// design discussion around `OrbOfAnnulment`/Chaos branching for why this is
/// needed at all.
const MAX_EXPLORED_STATES: usize = 500_000;

/// Every currency `find_likely_path` is willing to use. `VaalOrb` is excluded -
/// `backward()` (and `forward()`) don't implement it yet.
const SEARCHABLE_CURRENCIES: [Currency; 13] = [
    Currency::OrbOfTransmutation,
    Currency::GreaterOrbOfTransmutation,
    Currency::PerfectOrbOfTransmutation,
    Currency::OrbOfAugmentation,
    Currency::GreaterOrbOfAugmentation,
    Currency::PerfectOrbOfAugmentation,
    Currency::ExaltedOrb,
    Currency::GreaterExaltedOrb,
    Currency::PerfectExaltedOrb,
    Currency::ChaosOrb,
    Currency::GreaterChaosOrb,
    Currency::PerfectChaosOrb,
    Currency::OrbOfAnnulment,
];

/// Min-heap entry for Dijkstra over `-ln(probability)` "distance". Every edge
/// probability is in `(0, 1]`, so every distance is non-negative - a
/// probability-maximizing path is exactly a shortest `-ln` path, and standard
/// Dijkstra handles the cycles `OrbOfAnnulment`/Chaos introduce (unlike a plain
/// memoized recursion, which would recurse forever around them).
struct HeapEntry {
    distance: f64,
    key: StateKey,
}

impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.distance == other.distance
    }
}
impl Eq for HeapEntry {}
impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reversed so `BinaryHeap` (a max-heap) pops the smallest distance first.
        other
            .distance
            .partial_cmp(&self.distance)
            .unwrap_or(Ordering::Equal)
    }
}

/// One directional Dijkstra search: distance, state, and finalization status
/// per state, consolidated into a single map lookup instead of three parallel
/// `distance`/`nodes`/`visited` collections.
struct SearchRecord {
    state: ItemState,
    distance: f64,
    /// Currency + the key of the neighboring state this record's `via` points
    /// through. Direction-dependent: in the forward frontier this is the
    /// predecessor we were relaxed FROM; in the backward frontier it's the
    /// successor we were relaxed FROM on the way to `target`. See the two call
    /// sites in `find_likely_path` for which is which.
    via: Option<(Currency, StateKey)>,
    finalized: bool,
}

struct Frontier {
    records: HashMap<StateKey, SearchRecord>,
    heap: BinaryHeap<HeapEntry>,
}

impl Frontier {
    fn new(root_key: StateKey, root_state: ItemState) -> Self {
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
        heap.push(HeapEntry {
            distance: 0.0,
            key: root_key,
        });
        Frontier { records, heap }
    }

    fn peek_distance(&self) -> Option<f64> {
        self.heap.peek().map(|e| e.distance)
    }

    /// Pops the next not-yet-finalized state (skipping stale duplicate heap
    /// entries left behind by earlier relaxations) and finalizes it.
    fn pop_finalize(&mut self) -> Option<(StateKey, f64)> {
        while let Some(HeapEntry { distance, key }) = self.heap.pop() {
            let record = self.records.get_mut(&key).unwrap();
            if record.finalized {
                continue;
            }
            record.finalized = true;
            return Some((key, distance));
        }
        None
    }

    fn is_finalized(&self, key: &StateKey) -> bool {
        self.records.get(key).is_some_and(|r| r.finalized)
    }

    fn distance_of(&self, key: &StateKey) -> Option<f64> {
        self.records.get(key).map(|r| r.distance)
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
    /// every resulting neighbor.
    fn relax_all(
        &mut self,
        key: StateKey,
        distance: f64,
        edges: Vec<(Currency, ItemState, f64)>,
    ) {
        for (currency, neighbor_state, edge_probability) in edges {
            if edge_probability <= 0.0 {
                continue;
            }
            let neighbor_key = neighbor_state.key();
            if self.is_finalized(&neighbor_key) {
                continue;
            }

            let candidate_distance = distance + -(edge_probability / 100.0).ln();
            let improves = self
                .records
                .get(&neighbor_key)
                .is_none_or(|existing| candidate_distance < existing.distance);

            if improves {
                self.records.insert(
                    neighbor_key,
                    SearchRecord {
                        state: neighbor_state,
                        distance: candidate_distance,
                        via: Some((currency, key)),
                        finalized: false,
                    },
                );
                self.heap.push(HeapEntry {
                    distance: candidate_distance,
                    key: neighbor_key,
                });
            }
        }
    }
}

/// Finds the currency sequence most likely to turn `start` into exactly `target`,
/// across every currency in `SEARCHABLE_CURRENCIES`.
///
/// Bidirectional Dijkstra: one frontier expands forward from `start` via
/// `forward()`, the other expands backward from `target` via `backward()`
/// (`backward(X)` yields the reverse graph's out-edges from `X`). Both edge
/// weights are `-ln(probability)`, so a probability-maximizing path is exactly
/// a shortest `-ln` path - standard Dijkstra (and this meet-in-the-middle
/// variant of it) handles the cycles `OrbOfAnnulment`/Chaos introduce without
/// needing cycle detection.
///
/// Searching from both ends and stopping once the frontiers' lower bounds
/// cross the best complete path found (the standard termination check for
/// bidirectional Dijkstra) is what makes this tractable: with Annulment/Chaos
/// in play, a single-direction search has to fully explore a combinatorial
/// blow-up of "roll broad, prune" detours before ever reaching the other end,
/// while two frontiers growing toward each other only need to cover roughly
/// half that radius each.
pub fn find_likely_path(
    poe_data: &PoeData,
    start: &ItemState,
    target: &ItemState,
) -> Option<(f64, Vec<(Currency, ItemState)>)> {
    let context = CraftingContext::default();
    let start_key = start.key();
    let target_key = target.key();

    if start_key == target_key {
        return Some((1.0, Vec::new()));
    }

    let mut forward_frontier = Frontier::new(start_key, start.clone());
    let mut backward_frontier = Frontier::new(target_key, target.clone());

    let mut best: Option<(f64, StateKey)> = None;
    let mut explored: usize = 0;

    loop {
        let forward_top = forward_frontier.peek_distance();
        let backward_top = backward_frontier.peek_distance();

        if let Some((best_distance, _)) = best {
            let lower_bound = match (forward_top, backward_top) {
                (Some(f), Some(b)) => f + b,
                _ => f64::INFINITY,
            };
            if lower_bound >= best_distance {
                break;
            }
        }

        // Expand whichever frontier has the more promising (smaller) next
        // candidate, keeping the two searches growing in step.
        let expand_forward = match (forward_top, backward_top) {
            (Some(f), Some(b)) => f <= b,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => break,
        };

        explored += 1;
        if explored > MAX_EXPLORED_STATES {
            return None;
        }

        if expand_forward {
            let Some((key, distance)) = forward_frontier.pop_finalize() else {
                break;
            };
            if backward_frontier.is_finalized(&key) {
                let candidate = distance + backward_frontier.distance_of(&key).unwrap();
                if best.is_none_or(|(b, _)| candidate < b) {
                    best = Some((candidate, key));
                }
            }

            let edges = SEARCHABLE_CURRENCIES
                .iter()
                .flat_map(|&currency| {
                    currency
                        .forward(poe_data, forward_frontier.state_of(&key), &context)
                        .into_iter()
                        .map(move |s| {
                            let probability = s.probability;
                            (currency, s, probability)
                        })
                })
                .collect();
            forward_frontier.relax_all(key, distance, edges);
        } else {
            let Some((key, distance)) = backward_frontier.pop_finalize() else {
                break;
            };
            if forward_frontier.is_finalized(&key) {
                let candidate = distance + forward_frontier.distance_of(&key).unwrap();
                if best.is_none_or(|(b, _)| candidate < b) {
                    best = Some((candidate, key));
                }
            }

            let edges = SEARCHABLE_CURRENCIES
                .iter()
                .flat_map(|&currency| {
                    currency
                        .backward(poe_data, backward_frontier.state_of(&key), &context)
                        .into_iter()
                        .map(move |(s, p)| (currency, s, p))
                })
                .collect();
            backward_frontier.relax_all(key, distance, edges);
        }
    }

    let (best_distance, meeting_key) = best?;
    let probability = (-best_distance).exp();

    // Forward half: start -> meeting. `via` points toward start, so walking
    // from `meeting` collects steps in reverse chronological order.
    let mut path = Vec::new();
    let mut current = meeting_key;
    while current != start_key {
        let (currency, predecessor_key) = forward_frontier
            .via_of(&current)
            .expect("reachable forward state must have a `via`");
        path.push((currency, forward_frontier.state_of(&current).clone()));
        current = predecessor_key;
    }
    path.reverse();

    // Backward half: meeting -> target. `via` already points toward target, so
    // this comes out in chronological order directly.
    let mut current = meeting_key;
    while current != target_key {
        let (currency, next_key) = backward_frontier
            .via_of(&current)
            .expect("reachable backward state must have a `via`");
        path.push((currency, backward_frontier.state_of(&next_key).clone()));
        current = next_key;
    }

    Some((probability, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::importer::load_poe_data_cached;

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

        let (found_probability, path) =
            find_likely_path(&poe_data, &start, &after_augment).expect("path should be found");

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
}

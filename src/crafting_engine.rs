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

/// Finds every legal (weighting, modifier+tier)
fn eligible_modifier_tiers(
    base_item: &BaseItem,
    item: &ItemState,
    minimum_modifier_level: u8,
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

const MAX_STATE_MODIFIERS: usize = 6;

#[derive(PartialEq, Eq, Hash, Clone, Copy, Debug)]
pub struct StateKey {
    base_item_id: BaseItemId,
    item_level: u8,
    modifier_count: u8,
    modifiers: [(ModifierId, u8); MAX_STATE_MODIFIERS],
}

impl StateKey {
    // reserved
    const PADDING: (ModifierId, u8) = (ModifierId(u16::MAX), u8::MAX);
}

const MAX_EXPLORED_STATES: usize = 500_000;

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

        let edges = SEARCHABLE_CURRENCIES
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
            .collect();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::importer::load_poe_data_cached;

    const ALL_NON_VAAL_CURRENCIES: [Currency; 13] = [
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

        let empty = ItemState {
            item_level: 82,
            base_item_id: vile_robe.id,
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

        let mut checked = 0;
        for target in &states {
            for currency in ALL_NON_VAAL_CURRENCIES {
                for (predecessor, edge_probability) in currency.backward(&poe_data, target, &context)
                {
                    // `forward()` can legitimately list more than one entry
                    // for the same resulting key (e.g. Chaos removing mod A
                    // then re-adding it vs. removing mod B then re-adding it
                    // can both reproduce `target`) - the real probability of
                    // landing on `target` is their sum, not just one of them.
                    let forward_states = currency.forward(&poe_data, &predecessor, &context);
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

        assert!(checked > 100, "expected substantial coverage, only checked {checked} edges");
        println!("Checked {checked} backward/forward edge pairs for consistency");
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
}

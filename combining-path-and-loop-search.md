# Combining `find_optimal_path` and `find_loop_cost`

Both functions live in `src/crafting_engine.rs` and both answer "how do I craft
this item", but they solve genuinely different problems, which is why they
aren't - and can't trivially be - the same search.

## What each one actually computes

- **`find_optimal_path`** (`crafting_engine.rs:1053`, via `search` at
  `crafting_engine.rs:1083`) finds the single currency sequence most likely to
  turn an exact `start` state into an exact `target` state, with no retries.
  It's a Dijkstra/A*-style shortest-path search run **backward** from
  `target`, using `-log(probability)` as edge distance and
  `modifier_count_lower_bound` as an admissible heuristic. Correctness and
  pruning both rely on the standard shortest-path invariant: once a state is
  popped off the frontier, its distance is final and it is never revisited.

- **`find_loop_cost`** (`crafting_engine.rs:1241`) finds the expected number
  of applications of a small, caller-supplied action list needed to reach a
  `CraftingGoal` *predicate* (not an exact state), under a reactive
  retry-until-goal policy. It's a finite-state MDP, solved **forward** from
  `start` by discovering the full reachable state graph and then running
  value iteration (`crafting_engine.rs:1314`) to a fixed point:

  ```
  V[goal] = 0
  V[s] = min_a ( 1 + Σ_s' P(s'|s,a) · V[s'] )
  ```

## Why they can't just be merged

1. **Target shape differs.** `find_optimal_path` needs one concrete
   `ItemState` to invert via `currency.backward()`
   (`crafting_engine.rs:1133`). `find_loop_cost`'s goal is a predicate that
   many different states can satisfy. There's no single state to search
   backward from when the "target" is "any state matching this predicate".

2. **Retries imply cycles, which breaks Dijkstra's invariant.** The entire
   value of `find_loop_cost` is that a bad roll can send you back to a state
   you've already seen, and you try again. That coupling (a state's value can
   depend on a successor whose value depends back on it) means no state's
   value is "final" until the whole system of equations converges - the
   "pop once, never revisit" trick that makes Dijkstra fast and prunable
   simply doesn't apply.

3. **Pruning doesn't transfer.** Because nothing can be finalized early,
   `find_loop_cost` must discover essentially the *entire* forward-reachable
   subgraph under the given actions before it can solve anything (capped by
   `MAX_LOOP_STATES = 100_000`, `crafting_engine.rs:1211`). That's exactly why
   it's only ever invoked with a small, curated action list
   (`cli.rs:97-114`), never the full `SEARCHABLE_CURRENCIES` set
   `find_optimal_path` searches over - opening it up to all currencies would
   blow past that cap routinely.

## Does giving currencies a comparable cost fix the pruning problem?

No, not by itself. A per-currency cost only supplies edge weights; the
blocker is that `find_loop_cost`'s "distance" is an expected value defined by
a coupled, possibly-cyclic system of equations, not a sum along a single
path. Edge weights don't remove that coupling.

What would actually help is a different kind of bound: a **lower bound on the
value function itself** (the retry-cost analogue of
`modifier_count_lower_bound`, which only bounds single-path probability),
used inside an algorithm built for this - e.g. RTDP or LAO* - that expands
only states whose bound says they could still be on an optimal policy, while
still doing local value-iteration-style updates on whatever subgraph it does
expand. That reduces the explored set; it doesn't eliminate the need for a
cyclic fixed-point solve. It's also a meaningfully harder thing to derive
correctly than a per-currency cost, and it forces the same trade
`find_bounded_path` already makes on the exact-path search: giving up
`find_loop_cost`'s current "proven exact, not a heuristic cutoff" guarantee
(`crafting_engine.rs:1193-1202`) in exchange for bounded runtime.

## Pragmatic alternative

Rather than merging the two searches, extend `find_loop_cost`'s output to
reconstruct a representative *path*: walk the converged greedy policy forward
from `start` once. That gives a concrete currency sequence for the common
case (no bad rolls) without attempting to unify two algorithms built on
incompatible invariants.

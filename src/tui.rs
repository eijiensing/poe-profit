use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, List, ListState, Paragraph};

use crate::cli::{
    eligible_modifiers_for_ui, item_state_lines, loop_action_name, loop_path_lines,
    modifier_choice_label, path_lines, tier_choice_label,
};
use crate::crafting_engine::{
    CraftingGoal, Currency, ItemState, LoopAction, LoopSearchResult, ModifierRequirement, Omen,
    PathSearchResult, Rarity, StateModifier, find_loop_cost, find_optimal_path, rarity_affix_cap,
};
use crate::importer::{Affix, BaseItem, ModifierDefinition, ModifierTier, PoeData};

/// How often the event loop wakes up even with no key pressed - needed so a
/// search running on its background thread (see `App::run_search`) gets
/// noticed and the UI redraws (e.g. the "Searching..." elapsed-time readout)
/// without waiting on a keypress.
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Runs the dual-pane crafting item editor until the user quits it (Esc with
/// an empty search query at the top level, or Ctrl+C). `base_item` and
/// `item_level` are fixed for the whole session - only the two items'
/// modifiers and the active screen change. `poe_data` must outlive the
/// process (callers get this for free from `main`'s one-time load - see
/// `App::run_search` for why).
pub fn run_editor(poe_data: &'static PoeData, base_item: &'static BaseItem, item_level: u8) {
    let mut terminal = ratatui::init();
    let mut app = App::new(poe_data, base_item, item_level);

    while app.running {
        app.poll_search();
        let _ = terminal.draw(|frame| app.draw(frame));
        if event::poll(POLL_INTERVAL).unwrap_or(false) {
            if let Ok(Event::Key(key)) = event::read() {
                app.on_key(key);
            }
        }
    }

    ratatui::restore();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    Start,
    Target,
}

enum PickerState {
    Modifier {
        query: String,
        matches: Vec<&'static ModifierDefinition>,
        selected: usize,
    },
    Tier {
        modifier_definition: &'static ModifierDefinition,
        tiers: Vec<&'static ModifierTier>,
        selected: usize,
    },
}

enum Screen {
    Editor,
    /// A search is running on a background thread (see `App::run_search`) -
    /// `rx` yields its result once, without blocking the UI thread in the
    /// meantime, so the whole program still quits instantly on Ctrl+C even
    /// if the search itself takes a long time (e.g. a sparse start searched
    /// against a specific exact target - see `combining-path-and-loop-
    /// search.md`'s notes on why the exact search isn't always fast).
    Searching { started: Instant, rx: mpsc::Receiver<Vec<String>> },
    Results { lines: Vec<String>, scroll: u16 },
}

struct App {
    poe_data: &'static PoeData,
    base_item: &'static BaseItem,
    item_level: u8,
    start: Vec<StateModifier>,
    target: Vec<StateModifier>,
    focus: Pane,
    picker: PickerState,
    screen: Screen,
    running: bool,
    /// Set for the lifetime of a background search (even one abandoned via
    /// `Esc`, which drops the `Screen::Searching` that carries its `rx` but
    /// doesn't stop the thread) - `run_search` refuses to start another one
    /// while this is set, so an impatient Esc-then-F5-then-Esc-then-F5 can't
    /// pile up unboundedly many searches all competing for CPU at once.
    search_in_flight: Arc<AtomicBool>,
}

impl App {
    fn new(poe_data: &'static PoeData, base_item: &'static BaseItem, item_level: u8) -> Self {
        let mut app = App {
            poe_data,
            base_item,
            item_level,
            start: Vec::new(),
            target: Vec::new(),
            focus: Pane::Start,
            picker: PickerState::Modifier { query: String::new(), matches: Vec::new(), selected: 0 },
            screen: Screen::Editor,
            running: true,
            search_in_flight: Arc::new(AtomicBool::new(false)),
        };
        app.refresh_modifier_matches(String::new());
        app
    }

    fn focused_modifiers(&self) -> &Vec<StateModifier> {
        match self.focus {
            Pane::Start => &self.start,
            Pane::Target => &self.target,
        }
    }

    fn focused_modifiers_mut(&mut self) -> &mut Vec<StateModifier> {
        match self.focus {
            Pane::Start => &mut self.start,
            Pane::Target => &mut self.target,
        }
    }

    fn item_state_of(&self, modifiers: &[StateModifier]) -> ItemState {
        ItemState {
            item_level: self.item_level,
            base_item_id: self.base_item.id,
            rarity: derive_rarity(self.base_item, modifiers),
            modifiers: modifiers.to_vec(),
            sockets: Vec::new(),
            probability: 100.0,
        }
    }

    fn current_query(&self) -> &str {
        match &self.picker {
            PickerState::Modifier { query, .. } => query,
            PickerState::Tier { .. } => "",
        }
    }

    /// Recomputes the modifier picker's filtered list for the focused item
    /// and the given query, resetting the selection - called after every
    /// mutation (focus switch, add, undo, or a query edit).
    fn refresh_modifier_matches(&mut self, query: String) {
        // Gate eligibility on `Rare`'s cap rather than the item's current
        // *derived* rarity: `Normal`'s cap is 0/0, so gating on the derived
        // rarity would make the very first modifier unaddable. `Rare`'s cap
        // is a strict superset of `Magic`'s (same reasoning the old
        // `build_crafting_goal` used - see cli.rs history), so this never
        // over-permits anything the derived rarity wouldn't also allow once
        // it catches up.
        let matches: Vec<&'static ModifierDefinition> = eligible_modifiers_for_ui(
            self.base_item,
            self.item_level,
            Rarity::Rare,
            self.focused_modifiers(),
        )
        .into_iter()
        .filter(|md| subsequence_match(&query, &md.name))
        .collect();
        self.picker = PickerState::Modifier { query, matches, selected: 0 };
    }

    fn enter_tier_pick(&mut self, modifier_definition: &'static ModifierDefinition) {
        let mut tiers: Vec<&'static ModifierTier> = modifier_definition
            .tiers
            .iter()
            .filter(|t| t.item_level <= self.item_level)
            .collect();
        tiers.sort_by_key(|t| t.tier);
        self.picker = PickerState::Tier { modifier_definition, tiers, selected: 0 };
    }

    fn move_selection(&mut self, delta: isize) {
        match &mut self.picker {
            PickerState::Modifier { matches, selected, .. } => {
                if !matches.is_empty() {
                    *selected = cycle_index(*selected, delta, matches.len());
                }
            }
            PickerState::Tier { tiers, selected, .. } => {
                if !tiers.is_empty() {
                    *selected = cycle_index(*selected, delta, tiers.len());
                }
            }
        }
    }

    fn confirm_modifier_selection(&mut self) {
        let PickerState::Modifier { matches, selected, .. } = &self.picker else { return };
        let Some(&modifier_definition) = matches.get(*selected) else { return };
        self.enter_tier_pick(modifier_definition);
    }

    fn confirm_tier_selection(&mut self) {
        let PickerState::Tier { modifier_definition, tiers, selected } = &self.picker else {
            return;
        };
        let modifier_definition = *modifier_definition;
        let Some(&tier) = tiers.get(*selected) else { return };
        self.focused_modifiers_mut()
            .push(StateModifier { modifier_id: modifier_definition.id, tier: tier.tier });
        self.refresh_modifier_matches(String::new());
    }

    fn on_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.running = false;
            return;
        }

        if matches!(self.screen, Screen::Editor) {
            self.on_editor_key(key);
        } else if matches!(self.screen, Screen::Searching { .. }) {
            self.on_searching_key(key);
        } else {
            self.on_results_key(key);
        }
    }

    /// Checked every loop iteration (not just on a keypress) so a finished
    /// background search is noticed promptly - see `POLL_INTERVAL`.
    fn poll_search(&mut self) {
        if let Screen::Searching { rx, .. } = &self.screen {
            if let Ok(lines) = rx.try_recv() {
                self.screen = Screen::Results { lines, scroll: 0 };
            }
        }
    }

    fn on_searching_key(&mut self, key: KeyEvent) {
        // Abandons the in-flight search rather than cancelling it - its
        // background thread keeps running to completion, but with `rx`
        // dropped here its result is simply discarded (the `Sender::send`
        // in `run_search` fails silently, which is fine).
        if key.code == KeyCode::Esc {
            self.screen = Screen::Editor;
        }
    }

    fn on_editor_key(&mut self, key: KeyEvent) {
        if matches!(self.picker, PickerState::Modifier { .. }) {
            self.on_modifier_key(key);
        } else {
            self.on_tier_key(key);
        }
    }

    fn on_modifier_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Tab => {
                self.focus = match self.focus {
                    Pane::Start => Pane::Target,
                    Pane::Target => Pane::Start,
                };
                self.refresh_modifier_matches(String::new());
            }
            KeyCode::Esc => {
                if self.current_query().is_empty() {
                    self.running = false;
                } else {
                    self.refresh_modifier_matches(String::new());
                }
            }
            KeyCode::Backspace => {
                let mut query = self.current_query().to_string();
                if query.pop().is_some() {
                    self.refresh_modifier_matches(query);
                } else {
                    self.focused_modifiers_mut().pop();
                    self.refresh_modifier_matches(String::new());
                }
            }
            KeyCode::Up => self.move_selection(-1),
            KeyCode::Down => self.move_selection(1),
            KeyCode::Enter => self.confirm_modifier_selection(),
            KeyCode::F(5) => self.run_search(),
            KeyCode::Char(c) => {
                let mut query = self.current_query().to_string();
                query.push(c);
                self.refresh_modifier_matches(query);
            }
            _ => {}
        }
    }

    fn on_tier_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.refresh_modifier_matches(String::new()),
            KeyCode::Up => self.move_selection(-1),
            KeyCode::Down => self.move_selection(1),
            KeyCode::Enter => self.confirm_tier_selection(),
            _ => {}
        }
    }

    fn on_results_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('b') => self.screen = Screen::Editor,
            KeyCode::Up => {
                if let Screen::Results { scroll, .. } = &mut self.screen {
                    *scroll = scroll.saturating_sub(1);
                }
            }
            KeyCode::Down => {
                if let Screen::Results { scroll, .. } = &mut self.screen {
                    *scroll = scroll.saturating_add(1);
                }
            }
            KeyCode::F(5) => self.run_search(),
            _ => {}
        }
    }

    /// Kicks off both of the engine's searches against the currently built
    /// items on a background thread and switches to the `Searching` screen -
    /// `find_optimal_path` in particular can run for a long time for a
    /// sparse start searched against a specific exact target (the engine's
    /// own `benchmark_heavy_exact_target_search` test exists for exactly
    /// this case), and this must not block the UI thread or the whole
    /// program would become unresponsive - not even Ctrl+C would work -
    /// until it finished. `poe_data`/`base_item` are `&'static` (see
    /// `run_editor`), so they and the owned `start`/`target` states are the
    /// only things the spawned closure needs to capture.
    fn run_search(&mut self) {
        if self.search_in_flight.swap(true, Ordering::AcqRel) {
            return;
        }

        let start = self.item_state_of(&self.start);
        let target = self.item_state_of(&self.target);
        let poe_data = self.poe_data;
        let in_flight = Arc::clone(&self.search_in_flight);

        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let lines = run_search_capped(poe_data, &start, &target);
            in_flight.store(false, Ordering::Release);
            let _ = tx.send(lines);
        });

        self.screen = Screen::Searching { started: Instant::now(), rx };
    }

    fn draw(&self, frame: &mut Frame) {
        match &self.screen {
            Screen::Editor => self.draw_editor(frame),
            Screen::Searching { started, .. } => draw_searching(frame, started.elapsed()),
            Screen::Results { lines, scroll } => draw_results(frame, lines, *scroll),
        }
    }

    fn draw_editor(&self, frame: &mut Frame) {
        let [panes_area, picker_area, footer_area] = Layout::vertical([
            Constraint::Percentage(55),
            Constraint::Min(6),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        let [start_area, target_area] =
            Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
                .areas(panes_area);

        self.draw_pane(frame, start_area, Pane::Start, "START");
        self.draw_pane(frame, target_area, Pane::Target, "TARGET");
        self.draw_picker(frame, picker_area);

        let footer = Paragraph::new(
            "Tab: switch pane | type: search | ↑/↓: select | Enter: confirm | Backspace: undo \
             | Esc: back/quit | F5: search | Ctrl+C: quit",
        );
        frame.render_widget(footer, footer_area);
    }

    fn draw_pane(&self, frame: &mut Frame, area: Rect, pane: Pane, title: &str) {
        let modifiers = match pane {
            Pane::Start => &self.start,
            Pane::Target => &self.target,
        };
        let item_state = self.item_state_of(modifiers);
        let lines = item_state_lines(self.poe_data, &item_state);

        let border_style = if self.focus == pane {
            Style::default().fg(Color::Yellow)
        } else {
            Style::default()
        };
        let block = Block::bordered().title(title).border_style(border_style);
        let paragraph = Paragraph::new(lines.join("\n")).block(block);
        frame.render_widget(paragraph, area);
    }

    fn draw_picker(&self, frame: &mut Frame, area: Rect) {
        let [header_area, list_area] =
            Layout::vertical([Constraint::Length(3), Constraint::Min(1)]).areas(area);

        match &self.picker {
            PickerState::Modifier { query, matches, selected } => {
                let header = Paragraph::new(format!("> {query}"))
                    .block(Block::bordered().title("Search modifier"));
                frame.render_widget(header, header_area);

                let items: Vec<String> = matches.iter().map(|&md| modifier_choice_label(md)).collect();
                render_list(frame, list_area, "Modifiers", items, *selected);
            }
            PickerState::Tier { modifier_definition, tiers, selected } => {
                let header = Paragraph::new(format!("Tier for {}", modifier_definition.name))
                    .block(Block::bordered().title("Accept this tier or better"));
                frame.render_widget(header, header_area);

                let items: Vec<String> = tiers.iter().map(|&tier| tier_choice_label(tier)).collect();
                render_list(frame, list_area, "Tiers", items, *selected);
            }
        }
    }
}

fn render_list(frame: &mut Frame, area: Rect, title: &str, items: Vec<String>, selected: usize) {
    let has_items = !items.is_empty();
    let list = List::new(items)
        .block(Block::bordered().title(title))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    let mut state = ListState::default();
    if has_items {
        state.select(Some(selected));
    }
    frame.render_stateful_widget(list, area, &mut state);
}

fn draw_results(frame: &mut Frame, lines: &[String], scroll: u16) {
    let paragraph = Paragraph::new(lines.join("\n"))
        .block(Block::bordered().title("Results - Esc/b: back, F5: re-run, Ctrl+C: quit"))
        .scroll((scroll, 0));
    frame.render_widget(paragraph, frame.area());
}

fn draw_searching(frame: &mut Frame, elapsed: Duration) {
    let text = format!(
        "Searching... ({:.1}s elapsed)\n\n\
         Running find_optimal_path and find_loop_cost in the background. A sparse start \
         searched against a specific exact target can take a while (see \
         combining-path-and-loop-search.md) - Esc goes back to the editor and abandons this \
         search; Ctrl+C quits.",
        elapsed.as_secs_f64()
    );
    let paragraph = Paragraph::new(text).block(Block::bordered().title("Searching"));
    frame.render_widget(paragraph, frame.area());
}

/// Runs both of the engine's searches against `start`/`target` and renders a
/// combined report - see `combining-path-and-loop-search.md` for why this
/// shows both instead of picking one: the two searches answer genuinely
/// different questions, and deciding when a retry loop should hand off to a
/// deterministic finish is real crafting judgment this tool doesn't try to
/// automate. Runs on `App::run_search`'s background thread, so this takes
/// everything it needs by value/by `'static` reference rather than
/// borrowing from an `App`.
/// Runs `compute_search_lines` inside a rayon pool capped to leave at least
/// one core free, instead of letting it run on rayon's global pool (which
/// defaults to one thread per core). `find_optimal_path`/`find_loop_cost`
/// use `rayon::join` internally and can run for a long time (see
/// `App::run_search`'s doc comment) - without this cap, a search saturates
/// every core and the UI thread (polling for Ctrl+C, among everything else)
/// gets starved of scheduling time for as long as it runs.
fn run_search_capped(poe_data: &PoeData, start: &ItemState, target: &ItemState) -> Vec<String> {
    let threads =
        thread::available_parallelism().map(|n| n.get().saturating_sub(1).max(1)).unwrap_or(1);
    match rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
        Ok(pool) => pool.install(|| compute_search_lines(poe_data, start, target)),
        Err(_) => compute_search_lines(poe_data, start, target),
    }
}

fn compute_search_lines(poe_data: &PoeData, start: &ItemState, target: &ItemState) -> Vec<String> {
    let mut lines = vec!["=== Exact path (find_optimal_path) ===".to_string()];
    match find_optimal_path(poe_data, start, target) {
        PathSearchResult::Optimal { probability, path } => {
            lines.extend(path_lines(poe_data, start, probability, &path));
        }
        PathSearchResult::Bounded { .. } => unreachable!("find_optimal_path never bounds"),
        PathSearchResult::NoPathFound => {
            lines.push(
                "No path found - the target item is unreachable from the starting item."
                    .to_string(),
            );
        }
        PathSearchResult::SearchLimitReached => {
            lines.push("Search limit reached before a path could be resolved.".to_string());
        }
    }

    lines.push(String::new());
    lines.push("=== Loop cost (find_loop_cost) ===".to_string());
    let goal_requirements: Vec<ModifierRequirement> = target
        .modifiers
        .iter()
        .map(|sm| ModifierRequirement { modifier_id: sm.modifier_id, max_tier: sm.tier })
        .collect();
    if goal_requirements.is_empty() || target.rarity != Rarity::Rare {
        lines.push(
            "Skipped - the loop search only runs for a Rare target with at least one required \
             modifier."
                .to_string(),
        );
    } else {
        let goal = CraftingGoal { requirements: goal_requirements };
        let actions = default_loop_actions();
        match find_loop_cost(poe_data, start, &goal, &actions) {
            LoopSearchResult::Converged { expected_action_counts, representative_path } => {
                lines.push("Expected applications under the cost-minimizing policy:".to_string());
                for (action, count) in actions.iter().zip(&expected_action_counts) {
                    lines.push(format!(" - {}: {count:.3}", loop_action_name(*action)));
                }
                let total: f64 = expected_action_counts.iter().sum();
                lines.push(format!(" - Total applications: {total:.3}"));

                if representative_path.is_empty() {
                    lines.push("The starting item already satisfies the goal.".to_string());
                } else {
                    lines.push(String::new());
                    lines.push(
                        "A representative path if every roll goes the best possible way (bad \
                         rolls would retry from an earlier point instead):"
                            .to_string(),
                    );
                    lines.extend(loop_path_lines(poe_data, start, &representative_path));
                }
            }
            LoopSearchResult::GoalUnreachable => {
                lines.push(
                    "No policy over these actions can reach the goal with certainty - either no \
                     reachable state satisfies it, or every action risks a dead end these \
                     currencies can never recover from."
                        .to_string(),
                );
            }
            LoopSearchResult::SearchLimitReached => {
                lines.push("Search limit reached before the loop cost could be resolved.".to_string());
            }
        }
    }

    lines
}

/// 0 modifiers -> `Normal`; prefix/suffix counts both still fitting inside
/// `Rarity::Magic`'s cap -> `Magic`; otherwise -> `Rare`. Keeps rarity a
/// derived property of what's on the item instead of something picked
/// up front.
fn derive_rarity(base_item: &BaseItem, modifiers: &[StateModifier]) -> Rarity {
    if modifiers.is_empty() {
        return Rarity::Normal;
    }

    let prefix_count = modifiers
        .iter()
        .filter(|m| matches!(base_item.modifier(m.modifier_id).affix, Affix::Prefix))
        .count();
    let suffix_count = modifiers
        .iter()
        .filter(|m| matches!(base_item.modifier(m.modifier_id).affix, Affix::Suffix))
        .count();
    let (magic_prefix_cap, magic_suffix_cap) = rarity_affix_cap(base_item, Rarity::Magic);

    if prefix_count <= magic_prefix_cap as usize && suffix_count <= magic_suffix_cap as usize {
        Rarity::Magic
    } else {
        Rarity::Rare
    }
}

/// `query`'s characters must appear in `candidate`, in order, case-
/// insensitive - not necessarily contiguous. Replaces `inquire::Select`'s
/// built-in type-to-filter for the TUI's hand-rolled modifier/tier lists.
fn subsequence_match(query: &str, candidate: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let mut query_chars = query.chars().flat_map(char::to_lowercase);
    let mut want = query_chars.next();
    for c in candidate.chars().flat_map(char::to_lowercase) {
        if want == Some(c) {
            want = query_chars.next();
        }
    }
    want.is_none()
}

fn cycle_index(current: usize, delta: isize, len: usize) -> usize {
    let next = current as isize + delta;
    next.rem_euclid(len as isize) as usize
}

/// The currencies real retry loops are actually built from (chaos-spam /
/// exalt-and-prune, per `combining-path-and-loop-search.md` and the article
/// linked from the planning conversation) - a deliberately simple default
/// rather than an attempt to infer the "right" action set from the goal's
/// shape.
fn default_loop_actions() -> Vec<LoopAction> {
    vec![
        LoopAction { currency: Currency::ChaosOrb, omen: None },
        LoopAction { currency: Currency::ExaltedOrb, omen: None },
        LoopAction { currency: Currency::OrbOfAnnulment, omen: None },
        LoopAction { currency: Currency::OrbOfAnnulment, omen: Some(Omen::Whittling) },
    ]
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::importer::{PoeData, load_poe_data_cached};

    fn test_poe_data() -> &'static PoeData {
        Box::leak(Box::new(load_poe_data_cached("poec_data.json").expect("load poe data")))
    }

    fn press(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn type_str(app: &mut App, s: &str) {
        for c in s.chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
    }

    /// `run_search` returns immediately after handing the work to a
    /// background thread (see its doc comment) - tests poll `poll_search`
    /// the same way the real event loop does, instead of asserting on
    /// `app.screen` right after pressing the hotkey.
    fn wait_for_search(app: &mut App) {
        for _ in 0..200 {
            app.poll_search();
            if matches!(app.screen, Screen::Results { .. }) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("search did not complete in time");
    }

    #[test]
    fn tab_switches_focus() {
        let poe_data = test_poe_data();
        let base_item = poe_data.base_items.iter().find(|b| b.name == "Vile Robe").unwrap();
        let mut app = App::new(poe_data, base_item, 82);

        assert_eq!(app.focus, Pane::Start);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.focus, Pane::Target);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.focus, Pane::Start);
    }

    #[test]
    fn adding_a_modifier_updates_rarity_and_can_be_undone() {
        let poe_data = test_poe_data();
        let base_item = poe_data.base_items.iter().find(|b| b.name == "Vile Robe").unwrap();
        let mut app = App::new(poe_data, base_item, 82);

        let PickerState::Modifier { matches, .. } = &app.picker else { unreachable!() };
        assert!(!matches.is_empty(), "expected at least one addable modifier at the start");
        let target_name = matches[0].name.clone();

        type_str(&mut app, &target_name);
        let PickerState::Modifier { matches, selected, .. } = &app.picker else { unreachable!() };
        assert_eq!(matches[*selected].name, target_name, "typing the full name should select it");

        press(&mut app, KeyCode::Enter); // confirm modifier -> tier picker
        assert!(matches!(app.picker, PickerState::Tier { .. }));
        press(&mut app, KeyCode::Enter); // confirm first tier

        assert_eq!(app.start.len(), 1);
        assert_eq!(derive_rarity(base_item, &app.start), Rarity::Magic);

        // Undo via Backspace on an empty query.
        press(&mut app, KeyCode::Backspace);
        assert!(app.start.is_empty());
        assert_eq!(derive_rarity(base_item, &app.start), Rarity::Normal);
    }

    #[test]
    fn search_hotkey_produces_results_for_identical_items() {
        let poe_data = test_poe_data();
        let base_item = poe_data.base_items.iter().find(|b| b.name == "Vile Robe").unwrap();
        let mut app = App::new(poe_data, base_item, 82);

        press(&mut app, KeyCode::F(5));
        assert!(matches!(app.screen, Screen::Searching { .. }));
        wait_for_search(&mut app);

        let Screen::Results { lines, .. } = &app.screen else { panic!("expected results screen") };
        assert!(lines.iter().any(|l| l.contains("100.0000% probability (0 steps)")));
        assert!(lines.iter().any(|l| l.contains("Skipped")));

        // Esc goes back to the editor with items intact.
        press(&mut app, KeyCode::Esc);
        assert!(matches!(app.screen, Screen::Editor));
    }

    #[test]
    fn subsequence_match_is_case_insensitive_and_in_order() {
        assert!(subsequence_match("mxl", "Maximum Life"));
        assert!(subsequence_match("", "anything"));
        assert!(!subsequence_match("zz", "Maximum Life"));
        assert!(!subsequence_match("lm", "Maximum Life"));
    }

    #[test]
    fn draw_does_not_panic_on_editor_searching_and_results_screens() {
        let poe_data = test_poe_data();
        let base_item = poe_data.base_items.iter().find(|b| b.name == "Vile Robe").unwrap();
        let mut app = App::new(poe_data, base_item, 82);

        let backend = TestBackend::new(120, 40);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();

        press(&mut app, KeyCode::F(5));
        assert!(matches!(app.screen, Screen::Searching { .. }));
        terminal.draw(|frame| app.draw(frame)).unwrap();

        wait_for_search(&mut app);
        terminal.draw(|frame| app.draw(frame)).unwrap();
    }
}

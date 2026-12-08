use std::collections::HashSet;
use std::fmt;

use inquire::validator::Validation;
use inquire::{Confirm, CustomType, InquireError, MultiSelect, Select};

use crate::{
    crafting_engine::{
        CraftedItem, CraftingGoal, Currency, ItemState, LoopAction, LoopSearchResult,
        ModifierRequirement, Omen, PathSearchResult, Rarity, StateModifier, find_loop_cost,
        find_optimal_path, rarity_affix_cap,
    },
    importer::{Affix, BaseItem, ModifierDefinition, ModifierTier, ModifierType, PoeData, RollableValue},
};

/// Runs the interactive crafting-planner loop: pick a base item and item
/// level, build a starting item and a goal item modifier-by-modifier (with a
/// live preview after each addition), then search for and display the most
/// likely currency path between them. Keeps going until the user declines to
/// plan another item or cancels a prompt (Esc/Ctrl-C).
pub fn run(poe_data: &PoeData) {
    loop {
        match plan_one(poe_data) {
            Ok(true) => continue,
            Ok(false) => break,
            Err(_) => {
                println!("\nCancelled.");
                break;
            }
        }
    }
}

enum PlanMode {
    ExactTarget,
    LoopCost,
}

impl fmt::Display for PlanMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlanMode::ExactTarget => write!(f, "Find a path to an exact item"),
            PlanMode::LoopCost => write!(f, "Find the expected cost of a crafting loop"),
        }
    }
}

fn plan_one(poe_data: &PoeData) -> Result<bool, InquireError> {
    let mode = Select::new(
        "What do you want to do?",
        vec![PlanMode::ExactTarget, PlanMode::LoopCost],
    )
    .prompt()?;

    match mode {
        PlanMode::ExactTarget => plan_exact_target(poe_data),
        PlanMode::LoopCost => plan_loop_cost(poe_data),
    }
}

fn plan_exact_target(poe_data: &PoeData) -> Result<bool, InquireError> {
    let base_item = select_base_item(poe_data)?;
    let item_level = prompt_item_level()?;

    println!("\nBuild your STARTING item:");
    let start = build_item_state(poe_data, base_item, item_level)?;
    println!("\nStarting item:");
    print_item_state(poe_data, &start);

    println!("\nBuild your GOAL item:");
    let target = build_item_state(poe_data, base_item, item_level)?;
    println!("\nGoal item:");
    print_item_state(poe_data, &target);

    println!("\nSearching for the most likely crafting path...");
    match find_optimal_path(poe_data, &start, &target) {
        PathSearchResult::Optimal { probability, path } => {
            print_path(poe_data, &start, probability, &path)
        }
        PathSearchResult::Bounded { .. } => unreachable!("find_optimal_path never bounds"),
        PathSearchResult::NoPathFound => {
            println!("\nNo path found - the goal item is unreachable from the starting item.")
        }
        PathSearchResult::SearchLimitReached => {
            println!("\nSearch limit reached before a path could be resolved.")
        }
    }

    Confirm::new("\nPlan another item?")
        .with_default(true)
        .prompt()
}

/// Every currency `find_loop_cost` can be asked to loop with - mirrors
/// `crafting_engine`'s own (private) `SEARCHABLE_CURRENCIES`, minus
/// `VaalOrb` (not yet implemented - `forward`/`backward` both `todo!()`).
const LOOP_CURRENCIES: [Currency; 16] = [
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

struct CurrencyChoice(Currency);

impl fmt::Display for CurrencyChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", currency_name(self.0))
    }
}

/// Runs the "expected cost of a crafting loop" flow: build a starting item
/// (unconstrained other slots are implicit - the goal below is a predicate,
/// not an exact item), build the goal predicate, pick which currencies (and
/// optionally Omen of Whittling) the loop is allowed to use, then print the
/// cost-minimizing policy's expected applications per action.
fn plan_loop_cost(poe_data: &PoeData) -> Result<bool, InquireError> {
    let base_item = select_base_item(poe_data)?;
    let item_level = prompt_item_level()?;

    println!("\nBuild your STARTING item:");
    let start = build_item_state(poe_data, base_item, item_level)?;
    println!("\nStarting item:");
    print_item_state(poe_data, &start);

    println!(
        "\nBuild your GOAL (modifiers the item must end up with, at this tier or better - \
         other slots are left free):"
    );
    let goal = build_crafting_goal(base_item, item_level)?;
    print_crafting_goal(base_item, &goal);

    let currency_choices: Vec<CurrencyChoice> =
        LOOP_CURRENCIES.iter().map(|&c| CurrencyChoice(c)).collect();
    let selected = MultiSelect::new(
        "Select the currencies this loop is allowed to use (space to toggle, enter to confirm):",
        currency_choices,
    )
    .prompt()?;

    if selected.is_empty() {
        println!("\nNo currencies selected - nothing to search.");
        return Confirm::new("\nPlan another item?").with_default(true).prompt();
    }

    let mut actions: Vec<LoopAction> = Vec::new();
    for CurrencyChoice(currency) in selected {
        let omen = if matches!(currency, Currency::OrbOfAnnulment) {
            Confirm::new("Use Omen of Whittling with Orb of Annulment?")
                .with_default(false)
                .prompt()?
                .then_some(Omen::Whittling)
        } else {
            None
        };
        actions.push(LoopAction { currency, omen });
    }

    println!("\nSolving for expected cost...");
    match find_loop_cost(poe_data, &start, &goal, &actions) {
        LoopSearchResult::Converged {
            expected_action_counts,
        } => {
            println!("\nExpected applications under the cost-minimizing policy:");
            for (action, count) in actions.iter().zip(&expected_action_counts) {
                let omen_suffix = match action.omen {
                    Some(Omen::Whittling) => " + Omen of Whittling",
                    None => "",
                };
                println!(" - {}{omen_suffix}: {count:.3}", currency_name(action.currency));
            }
            let total: f64 = expected_action_counts.iter().sum();
            println!(" - Total applications: {total:.3}");
        }
        LoopSearchResult::GoalUnreachable => {
            println!(
                "\nNo policy over these actions can reach the goal with certainty - either no \
                 reachable state satisfies it, or every action risks a dead end these \
                 currencies can never recover from (e.g. Exalt alone can fill every slot with \
                 the wrong modifiers with no way to remove one)."
            );
        }
        LoopSearchResult::SearchLimitReached => {
            println!("\nSearch limit reached before the loop cost could be resolved.")
        }
    }

    Confirm::new("\nPlan another item?")
        .with_default(true)
        .prompt()
}

/// Interactively builds a `CraftingGoal`: repeatedly pick a modifier family
/// and the worst tier still acceptable for it ("this tier or better"),
/// leaving every other modifier slot unconstrained. Unlike
/// `build_item_state`, this never tracks affix-cap/family-exclusion state
/// across picks - a goal is a predicate over a finished item, not a
/// slot-by-slot build, so requiring two mutually-exclusive modifiers is
/// allowed here and simply surfaces as `LoopSearchResult::GoalUnreachable`
/// later.
fn build_crafting_goal(base_item: &BaseItem, item_level: u8) -> Result<CraftingGoal, InquireError> {
    let mut requirements: Vec<ModifierRequirement> = Vec::new();

    loop {
        // A goal is a predicate over a finished item, not tied to any one
        // rarity, so it's built against `Rare`'s cap - the most permissive
        // of the three and the rarity any fully-crafted item ends up as.
        let eligible: Vec<&ModifierDefinition> =
            eligible_modifiers_for_ui(base_item, item_level, Rarity::Rare, &[])
                .into_iter()
                .filter(|md| !requirements.iter().any(|r| r.modifier_id == md.id))
                .collect();

        if eligible.is_empty() {
            println!("(No further modifiers available to require.)");
            break;
        }

        let mut options: Vec<ModifierChoice> = eligible.into_iter().map(ModifierChoice::Add).collect();
        options.push(ModifierChoice::Done);

        let choice = Select::new("Require a modifier (family):", options).prompt()?;
        let modifier_definition = match choice {
            ModifierChoice::Done => break,
            ModifierChoice::Add(md) => md,
        };

        let mut tiers: Vec<&ModifierTier> = modifier_definition
            .tiers
            .iter()
            .filter(|t| t.item_level <= item_level)
            .collect();
        tiers.sort_by_key(|t| t.tier);

        let mut tier_choices: Vec<TierChoice> = tiers.into_iter().map(TierChoice::Pick).collect();
        tier_choices.push(TierChoice::Back);

        let tier_choice = Select::new("Accept this tier or better:", tier_choices).prompt()?;
        let tier = match tier_choice {
            TierChoice::Back => continue,
            TierChoice::Pick(tier) => tier,
        };

        requirements.push(ModifierRequirement {
            modifier_id: modifier_definition.id,
            max_tier: tier.tier,
        });
    }

    Ok(CraftingGoal { requirements })
}

fn print_crafting_goal(base_item: &BaseItem, goal: &CraftingGoal) {
    println!("\nGoal - item must have all of:");
    if goal.requirements.is_empty() {
        println!("  (no requirements)");
        return;
    }
    for req in &goal.requirements {
        let md = base_item.modifier(req.modifier_id);
        println!("  - {} (tier {} or better)", md.name, req.max_tier);
    }
}

fn select_base_item(poe_data: &PoeData) -> Result<&BaseItem, InquireError> {
    let choices: Vec<BaseItemChoice> = poe_data
        .base_items
        .iter()
        .map(|base_item| BaseItemChoice { base_item })
        .collect();

    let choice = Select::new("Select a base item:", choices).prompt()?;
    Ok(choice.base_item)
}

fn prompt_item_level() -> Result<u8, InquireError> {
    CustomType::<u8>::new("Item level:")
        .with_default(82)
        .with_error_message("Please enter a number between 1 and 100")
        .with_validator(|v: &u8| {
            if (1..=100).contains(v) {
                Ok(Validation::Valid)
            } else {
                Ok(Validation::Invalid("Item level must be between 1 and 100".into()))
            }
        })
        .prompt()
}

/// Interactively builds an `ItemState`: first the item's rarity (which fixes
/// its affix cap), then repeatedly picking a modifier family and a tier for
/// it, showing an updated preview after every addition. Stops when the user
/// picks "Done" or no further modifier can legally be added (affix caps
/// reached).
fn build_item_state(
    poe_data: &PoeData,
    base_item: &BaseItem,
    item_level: u8,
) -> Result<ItemState, InquireError> {
    let rarity = prompt_rarity()?;
    let mut modifiers: Vec<StateModifier> = Vec::new();

    loop {
        let eligible = eligible_modifiers_for_ui(base_item, item_level, rarity, &modifiers);
        if eligible.is_empty() {
            println!("(No further modifiers can be added - affix caps reached.)");
            break;
        }

        let mut options: Vec<ModifierChoice> =
            eligible.into_iter().map(ModifierChoice::Add).collect();
        options.push(ModifierChoice::Done);

        let choice = Select::new("Add a modifier (family):", options).prompt()?;
        let modifier_definition = match choice {
            ModifierChoice::Done => break,
            ModifierChoice::Add(md) => md,
        };

        let mut tiers: Vec<&ModifierTier> = modifier_definition
            .tiers
            .iter()
            .filter(|t| t.item_level <= item_level)
            .collect();
        tiers.sort_by_key(|t| t.tier);

        let mut tier_choices: Vec<TierChoice> =
            tiers.into_iter().map(TierChoice::Pick).collect();
        tier_choices.push(TierChoice::Back);

        let tier_choice = Select::new("Select tier:", tier_choices).prompt()?;
        let tier = match tier_choice {
            TierChoice::Back => continue,
            TierChoice::Pick(tier) => tier,
        };

        modifiers.push(StateModifier {
            modifier_id: modifier_definition.id,
            tier: tier.tier,
        });

        let preview = ItemState {
            item_level,
            base_item_id: base_item.id,
            rarity,
            modifiers: modifiers.clone(),
            sockets: Vec::new(),
            probability: 100.0,
        };
        println!();
        print_item_state(poe_data, &preview);
    }

    Ok(ItemState {
        item_level,
        base_item_id: base_item.id,
        rarity,
        modifiers,
        sockets: Vec::new(),
        probability: 100.0,
    })
}

struct RarityChoice(Rarity);

impl fmt::Display for RarityChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", rarity_name(self.0))
    }
}

fn prompt_rarity() -> Result<Rarity, InquireError> {
    let choices = vec![
        RarityChoice(Rarity::Normal),
        RarityChoice(Rarity::Magic),
        RarityChoice(Rarity::Rare),
    ];
    let choice = Select::new("Item rarity:", choices)
        .with_starting_cursor(2)
        .prompt()?;
    Ok(choice.0)
}

fn rarity_name(rarity: Rarity) -> &'static str {
    match rarity {
        Rarity::Normal => "Normal",
        Rarity::Magic => "Magic",
        Rarity::Rare => "Rare",
    }
}

/// Mirrors the crafting engine's own `eligible_modifier_tiers` affix-cap and
/// family-exclusion rules (see `crafting_engine`), so the item a user builds
/// here is always one the search can actually reach or start from.
fn eligible_modifiers_for_ui<'a>(
    base_item: &'a BaseItem,
    item_level: u8,
    rarity: Rarity,
    current: &[StateModifier],
) -> Vec<&'a ModifierDefinition> {
    let (prefix_cap, suffix_cap) = rarity_affix_cap(base_item, rarity);

    let prefix_count = current
        .iter()
        .filter(|m| matches!(base_item.modifier(m.modifier_id).affix, Affix::Prefix))
        .count();
    let suffix_count = current
        .iter()
        .filter(|m| matches!(base_item.modifier(m.modifier_id).affix, Affix::Suffix))
        .count();

    let forbidden_families: HashSet<_> = current
        .iter()
        .flat_map(|m| base_item.modifier(m.modifier_id).modifier_families.iter())
        .collect();

    base_item
        .modifier_definitions
        .iter()
        .filter(|md| {
            matches!(md.modifier_type, ModifierType::Base)
                && matches!(md.affix, Affix::Prefix | Affix::Suffix)
        })
        .filter(move |md| {
            if matches!(md.affix, Affix::Prefix) && prefix_count >= prefix_cap as usize {
                return false;
            }
            if matches!(md.affix, Affix::Suffix) && suffix_count >= suffix_cap as usize {
                return false;
            }
            if md
                .modifier_families
                .iter()
                .any(|f| forbidden_families.contains(f))
            {
                return false;
            }
            md.tiers.iter().any(|t| t.item_level <= item_level)
        })
        .collect()
}

struct BaseItemChoice<'a> {
    base_item: &'a BaseItem,
}

impl fmt::Display for BaseItemChoice<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.base_item.name, self.base_item.item_group_name)
    }
}

enum ModifierChoice<'a> {
    Add(&'a ModifierDefinition),
    Done,
}

impl fmt::Display for ModifierChoice<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModifierChoice::Add(md) => {
                let affix = match md.affix {
                    Affix::Prefix => "Prefix",
                    Affix::Suffix => "Suffix",
                    _ => "?",
                };
                write!(f, "[{affix}] {}", md.name)
            }
            ModifierChoice::Done => write!(f, "(Done adding modifiers)"),
        }
    }
}

enum TierChoice<'a> {
    Pick(&'a ModifierTier),
    Back,
}

impl fmt::Display for TierChoice<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TierChoice::Pick(tier) => write!(
                f,
                "Tier {} (ilvl {}+) {}",
                tier.tier,
                tier.item_level,
                format_values(&tier.values)
            ),
            TierChoice::Back => write!(f, "(Back - don't add this modifier)"),
        }
    }
}

fn currency_name(currency: Currency) -> &'static str {
    match currency {
        Currency::OrbOfTransmutation => "Orb of Transmutation",
        Currency::GreaterOrbOfTransmutation => "Greater Orb of Transmutation",
        Currency::PerfectOrbOfTransmutation => "Perfect Orb of Transmutation",
        Currency::OrbOfAugmentation => "Orb of Augmentation",
        Currency::GreaterOrbOfAugmentation => "Greater Orb of Augmentation",
        Currency::PerfectOrbOfAugmentation => "Perfect Orb of Augmentation",
        Currency::RegalOrb => "Regal Orb",
        Currency::GreaterRegalOrb => "Greater Regal Orb",
        Currency::PerfectRegalOrb => "Perfect Regal Orb",
        Currency::ExaltedOrb => "Exalted Orb",
        Currency::GreaterExaltedOrb => "Greater Exalted Orb",
        Currency::PerfectExaltedOrb => "Perfect Exalted Orb",
        Currency::ChaosOrb => "Chaos Orb",
        Currency::GreaterChaosOrb => "Greater Chaos Orb",
        Currency::PerfectChaosOrb => "Perfect Chaos Orb",
        Currency::OrbOfAnnulment => "Orb of Annulment",
        Currency::VaalOrb => "Vaal Orb",
    }
}

fn print_path(
    poe_data: &PoeData,
    start: &ItemState,
    probability: f64,
    path: &[(Currency, ItemState)],
) {
    let steps = path.len();
    println!(
        "\nFound a path with {:.4}% probability ({steps} step{}):",
        probability * 100.0,
        if steps == 1 { "" } else { "s" }
    );

    print_item_state(poe_data, start);
    for (i, (currency, state)) in path.iter().enumerate() {
        println!("\n   | apply {}  (step {}/{steps})\n   v", currency_name(*currency), i + 1);
        print_item_state(poe_data, state);
    }
}

/// Prints an `ItemState` - the representation the crafting engine searches
/// over, carrying modifier tiers but no rolled values - in the same boxed
/// style as `print_item`.
pub fn print_item_state(poe_data: &PoeData, item: &ItemState) {
    let base_item = poe_data.base_item(item.base_item_id);

    let modifier_texts: Vec<String> = item
        .modifiers
        .iter()
        .map(|sm| {
            let modifier_definition = base_item.modifier(sm.modifier_id);
            let tier = modifier_definition
                .tiers
                .iter()
                .find(|t| t.tier == sm.tier)
                .expect("state modifier tier to exist on its definition");

            modifier_text(&modifier_definition.name, &tier.values, &modifier_definition.affix, tier.tier)
        })
        .collect();

    let title = format!("{} ({})", base_item.name, rarity_name(item.rarity));
    print_box(&title, item.item_level, &modifier_texts);
}

pub fn print_item(poe_data: &PoeData, crafted_item: &CraftedItem) {
    let base_item = poe_data.base_item(crafted_item.base_item_id);

    let modifier_texts = crafted_item
        .modifiers
        .iter()
        .map(|rm| {
            let modifier_definition = base_item.modifier(rm.modifier_id);

            let tier = modifier_definition
                .tiers
                .iter()
                .find(|t| {
                    t.values.iter().enumerate().all(|(i, vd)| {
                        let rolled_value = rm.values.get(i).expect("Rolled value to exist");
                        match vd {
                            RollableValue::Between((min, max)) => {
                                rolled_value >= min && rolled_value <= max
                            }
                            RollableValue::Fixed(value) => value == rolled_value,
                        }
                    })
                })
                .unwrap();

            rolled_modifier_text(
                &modifier_definition.name,
                &rm.values,
                &modifier_definition.affix,
                tier.tier,
            )
        })
        .collect::<Vec<_>>();

    print_box(&base_item.name, crafted_item.item_level, &modifier_texts);
}

fn print_box(title: &str, item_level: u8, modifier_texts: &[String]) {
    let item_level_text = format!("Item level: {item_level}");
    let no_modifiers_text = "(no modifiers)";

    let width = modifier_texts
        .iter()
        .map(String::as_str)
        .chain([title, item_level_text.as_str(), no_modifiers_text])
        .map(str::len)
        .max()
        .unwrap_or(0)
        + 4;

    println!("╔{:═^width$}╗", "");
    println!("║{:^width$}║", title);
    println!("╠{:═^width$}╣", "");
    println!("║{:^width$}║", item_level_text);
    println!("╠{:═^width$}╣", "");

    if modifier_texts.is_empty() {
        println!("║{:^width$}║", no_modifiers_text);
    } else {
        for modifier_text in modifier_texts {
            println!("║{:^width$}║", modifier_text);
        }
    }

    println!("╚{:═^width$}╝", "");
}

fn format_values(values: &[RollableValue]) -> String {
    values
        .iter()
        .map(|v| match v {
            RollableValue::Fixed(value) => value.to_string(),
            RollableValue::Between((min, max)) => format!("[{min}-{max}]"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn modifier_text(name: &str, values: &[RollableValue], affix: &Affix, tier: u8) -> String {
    let affix_letter = affix_letter(affix);
    let mut text = format!("({affix_letter}{tier}) {name}");
    for v in values {
        let formatted = match v {
            RollableValue::Fixed(value) => value.to_string(),
            RollableValue::Between((min, max)) => format!("[{min}-{max}]"),
        };
        text = text.replacen('#', &formatted, 1);
    }
    text
}

fn rolled_modifier_text(name: &str, values: &Vec<f32>, affix: &Affix, tier: u8) -> String {
    let affix_letter = affix_letter(affix);
    let mut modifier_text = format!("({affix_letter}{tier}) {name}");
    for v in values.iter() {
        modifier_text = modifier_text.as_str().replacen("#", &v.to_string(), 1);
    }
    modifier_text
}

fn affix_letter(affix: &Affix) -> &'static str {
    match affix {
        Affix::Prefix => "P",
        Affix::Suffix => "S",
        _ => "",
    }
}

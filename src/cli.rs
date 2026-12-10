use std::collections::HashSet;
use std::fmt;

use inquire::validator::Validation;
use inquire::{Confirm, CustomType, InquireError, Select};

use crate::{
    crafting_engine::{
        CraftedItem, Currency, ItemState, LoopAction, Omen, Rarity, StateModifier,
        rarity_affix_cap,
    },
    importer::{Affix, BaseItem, ModifierDefinition, ModifierTier, ModifierType, PoeData, RollableValue},
    tui,
};

/// Runs the interactive crafting-planner loop: pick a base item and item
/// level, then hand off to the dual-pane TUI editor (`tui::run_editor`) to
/// build a starting item and a target item side by side and search for a
/// crafting path between them. Keeps going until the user declines to plan
/// another item or cancels a prompt (Esc/Ctrl-C).
pub fn run(poe_data: &'static PoeData) {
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

fn plan_one(poe_data: &'static PoeData) -> Result<bool, InquireError> {
    let base_item = select_base_item(poe_data)?;
    let item_level = prompt_item_level()?;

    tui::run_editor(poe_data, base_item, item_level);

    Confirm::new("\nPlan another item?")
        .with_default(true)
        .prompt()
}

fn select_base_item(poe_data: &'static PoeData) -> Result<&'static BaseItem, InquireError> {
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

/// Mirrors the crafting engine's own `eligible_modifier_tiers` affix-cap and
/// family-exclusion rules (see `crafting_engine`), so the item the TUI editor
/// builds is always one the search can actually reach or start from.
pub(crate) fn eligible_modifiers_for_ui<'a>(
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

/// Display label for a modifier family in the TUI's modifier picker list.
pub(crate) fn modifier_choice_label(md: &ModifierDefinition) -> String {
    let affix = match md.affix {
        Affix::Prefix => "Prefix",
        Affix::Suffix => "Suffix",
        _ => "?",
    };
    format!("[{affix}] {}", md.name)
}

/// Display label for a modifier tier in the TUI's tier picker list.
pub(crate) fn tier_choice_label(tier: &ModifierTier) -> String {
    format!("Tier {} (ilvl {}+) {}", tier.tier, tier.item_level, format_values(&tier.values))
}

fn rarity_name(rarity: Rarity) -> &'static str {
    match rarity {
        Rarity::Normal => "Normal",
        Rarity::Magic => "Magic",
        Rarity::Rare => "Rare",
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

pub(crate) fn loop_action_name(action: LoopAction) -> String {
    match action.omen {
        Some(Omen::Whittling) => format!("{} + Omen of Whittling", currency_name(action.currency)),
        None => currency_name(action.currency).to_string(),
    }
}

/// Lines for the most likely currency path `find_optimal_path` found,
/// starting with a probability/step-count header, then `start`'s box
/// followed by one "apply <currency>" arrow and box per step.
pub(crate) fn path_lines(
    poe_data: &PoeData,
    start: &ItemState,
    probability: f64,
    path: &[(Currency, ItemState)],
) -> Vec<String> {
    let steps = path.len();
    let mut lines = vec![format!(
        "Found a path with {:.4}% probability ({steps} step{}):",
        probability * 100.0,
        if steps == 1 { "" } else { "s" }
    )];

    lines.push(String::new());
    lines.extend(item_state_lines(poe_data, start));
    for (i, (currency, state)) in path.iter().enumerate() {
        lines.push(String::new());
        lines.push(format!("   | apply {}  (step {}/{steps})", currency_name(*currency), i + 1));
        lines.push("   v".to_string());
        lines.extend(item_state_lines(poe_data, state));
    }
    lines
}

/// Lines for the representative path `find_loop_cost` reconstructs from its
/// converged policy - one concrete currency sequence assuming every roll
/// lands on its best possible outcome, in the same boxed style as
/// `path_lines`, but with no probability header (a loop has no single-path
/// probability).
pub(crate) fn loop_path_lines(
    poe_data: &PoeData,
    start: &ItemState,
    path: &[(LoopAction, ItemState)],
) -> Vec<String> {
    let steps = path.len();
    let mut lines = item_state_lines(poe_data, start);
    for (i, (action, state)) in path.iter().enumerate() {
        lines.push(String::new());
        lines.push(format!("   | apply {}  (step {}/{steps})", loop_action_name(*action), i + 1));
        lines.push("   v".to_string());
        lines.extend(item_state_lines(poe_data, state));
    }
    lines
}

/// Lines for an `ItemState` - the representation the crafting engine
/// searches over, carrying modifier tiers but no rolled values - in the same
/// boxed style as `print_item`.
pub(crate) fn item_state_lines(poe_data: &PoeData, item: &ItemState) -> Vec<String> {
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
    box_lines(&title, item.item_level, &modifier_texts)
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

    for line in box_lines(&base_item.name, crafted_item.item_level, &modifier_texts) {
        println!("{line}");
    }
}

fn box_lines(title: &str, item_level: u8, modifier_texts: &[String]) -> Vec<String> {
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

    let mut lines = vec![
        format!("╔{:═^width$}╗", ""),
        format!("║{:^width$}║", title),
        format!("╠{:═^width$}╣", ""),
        format!("║{:^width$}║", item_level_text),
        format!("╠{:═^width$}╣", ""),
    ];

    if modifier_texts.is_empty() {
        lines.push(format!("║{:^width$}║", no_modifiers_text));
    } else {
        for modifier_text in modifier_texts {
            lines.push(format!("║{:^width$}║", modifier_text));
        }
    }

    lines.push(format!("╚{:═^width$}╝", ""));
    lines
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

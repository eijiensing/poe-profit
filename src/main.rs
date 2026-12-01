use crate::{
    crafting_engine::{
        CraftedItem, CraftingContext, Currency, ItemState, PathSearchResult, RolledModifier,
        find_optimal_path,
    },
    importer::{Affix, load_poe_data_cached},
};

mod cli;
mod crafting_engine;
mod importer;

fn main() {
    let poe_data =
        load_poe_data_cached("poec_data.json").expect("Failed to load and parse database");

    let vile_robe = poe_data
        .base_items
        .iter()
        .find(|mbi| mbi.name == "Vile Robe")
        .unwrap();

    let spirit_prefix = vile_robe
        .modifier_definitions
        .iter()
        .find(|md| md.name == "+# to Spirit" && md.affix == Affix::Prefix)
        .unwrap();

    let my_vile_robe = CraftedItem {
        item_level: 82,
        base_item_id: vile_robe.id,
        modifiers: vec![RolledModifier {
            modifier_id: spirit_prefix.id,
            values: vec![58f32],
        }],
    };

    cli::print_item(&poe_data, &my_vile_robe);

    let start = ItemState {
        item_level: 82,
        base_item_id: vile_robe.id,
        modifiers: vec![],
        sockets: vec![],
        probability: 100f64,
    };

    let next_states =
        Currency::OrbOfTransmutation.forward(&poe_data, &start, &CraftingContext::default());

    for ns in &next_states {
        println!(
            "{:.2}% | Tier {} | {}",
            ns.probability,
            ns.modifiers.first().unwrap().tier,
            vile_robe
                .modifier_definitions
                .iter()
                .find(|md| md.id == ns.modifiers.first().unwrap().modifier_id)
                .unwrap()
                .name
                .clone(),
        )
    }

    // Pick one reachable single-modifier state as the target for the backward
    // search demo, so the target's tier is guaranteed consistent with the data.
    let target = next_states
        .into_iter()
        .find(|ns| ns.modifiers.first().unwrap().modifier_id == spirit_prefix.id)
        .expect("Transmutation should be able to roll the Spirit prefix on this base");

    println!("\nSearching for the most likely path to: {target:?}");

    match find_optimal_path(&poe_data, &start, &target) {
        PathSearchResult::Optimal { probability, path } => {
            println!("Found optimal path with {:.4}% probability:", probability * 100.0);
            for (currency, state) in path {
                println!("  {currency:?} -> {state:?}");
            }
        }
        PathSearchResult::Bounded { .. } => unreachable!("find_optimal_path never bounds"),
        PathSearchResult::NoPathFound => println!("No path found - target is unreachable."),
        PathSearchResult::SearchLimitReached => println!("Search limit reached before resolving."),
    }
}

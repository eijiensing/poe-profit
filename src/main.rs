use crate::importer::load_poe_data_cached;

mod cli;
mod crafting_engine;
mod importer;

fn main() {
    let poe_data =
        load_poe_data_cached("poec_data.json").expect("Failed to load and parse database");

    cli::run(&poe_data);
}

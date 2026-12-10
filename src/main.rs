use crate::importer::load_poe_data_cached;

mod cli;
mod crafting_engine;
mod importer;
mod tui;

fn main() {
    // Leaked deliberately: the crafting-planner TUI runs its searches on a
    // background thread (see `tui::App::run_search`) so the UI stays
    // responsive, which means `poe_data` must outlive that thread - trivially
    // true since it lives for the rest of the process anyway.
    let poe_data: &'static _ = Box::leak(Box::new(
        load_poe_data_cached("poec_data.json").expect("Failed to load and parse database"),
    ));

    cli::run(poe_data);
}

pub mod commands;
pub mod core;
pub mod elevated;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::probe_api,
            commands::apply_fixed,
            commands::apply_fastfail,
            commands::restore_default,
            commands::restart_steam,
            commands::open_data_dir,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Steam Login Booster");
}

mod commands;
mod error;
mod state;

use tracing_subscriber::EnvFilter;

pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    tauri::Builder::default()
        .manage(state::AppState::with_sample_data())
        .invoke_handler(tauri::generate_handler![
            commands::list_servers,
            commands::server_overview,
            commands::list_container_groups,
        ])
        .run(tauri::generate_context!())
        .expect("error while running NEM Docker Kit");
}

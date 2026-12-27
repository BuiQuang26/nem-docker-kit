mod commands;
mod error;
mod form;
mod forward;
mod reconnect;
mod state;
mod terminal;
mod transfer;

use tauri::Manager;
use tracing_subscriber::EnvFilter;

pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    tauri::Builder::default()
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            tracing::info!(dir = %data_dir.display(), "data folder");
            let state = state::AppState::open(&data_dir, state::Options::from_env())
                .map_err(|e| format!("cannot open storage: {}", e.message))?;
            app.manage(state);
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let state = handle.state::<state::AppState>();
                state
                    .supervise(|run| {
                        let handle = handle.clone();
                        tauri::async_runtime::spawn(async move {
                            handle.state::<state::AppState>().reconnect(run).await;
                        });
                    })
                    .await;
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_servers,
            commands::server_overview,
            commands::list_container_groups,
            commands::list_images,
            commands::disk_usage,
            commands::recent_events,
            commands::list_events,
            commands::event_store_status,
            commands::install_event_store,
            commands::remove_event_store,
            commands::host_stats,
            commands::container_action,
            commands::remove_container,
            commands::inspect_container,
            commands::container_logs,
            commands::container_stats,
            commands::list_container_files,
            commands::read_container_file,
            transfer::download_container_file,
            transfer::pick_upload_files,
            transfer::upload_container_file,
            transfer::cancel_transfer,
            commands::inspect_image,
            commands::pull_image,
            commands::list_registry_logins,
            commands::registry_login,
            commands::registry_logout,
            commands::remove_image,
            commands::prune_images,
            commands::list_volumes,
            commands::volume_usage,
            commands::inspect_volume,
            commands::create_volume,
            commands::remove_volume,
            commands::prune_volumes,
            commands::list_networks,
            commands::inspect_network,
            commands::create_network,
            commands::run_container,
            commands::remove_network,
            commands::connect_network,
            commands::disconnect_network,
            commands::prune_networks,
            commands::list_compose_files,
            commands::check_compose_file,
            commands::save_compose_file,
            commands::run_compose,
            commands::list_port_forwards,
            commands::save_port_forward,
            commands::enable_port_forward,
            commands::delete_port_forward,
            commands::connect_server,
            commands::disconnect_server,
            commands::test_connection,
            commands::save_server,
            commands::delete_server,
            commands::trust_host_key,
            commands::server_secret_status,
            commands::list_agent_keys,
            commands::import_ssh_config,
            commands::open_terminal,
            commands::terminal_input,
            commands::terminal_resize,
            commands::close_terminal,
        ])
        .build(tauri::generate_context!())
        .expect("error while running NEM Docker Kit")
        .run(|app, event| {
            // Docker keeps a container shell running when its stream closes.
            // `Exit`, not `ExitRequested`: macOS sends only this one on Cmd+Q.
            if let tauri::RunEvent::Exit = event
                && let Some(state) = app.try_state::<state::AppState>()
            {
                tauri::async_runtime::block_on(state.terminals.close_all_and_wait());
            }
        });
}

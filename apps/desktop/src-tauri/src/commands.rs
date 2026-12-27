//! Tauri commands. Names and payloads mirror `src/api/types.ts`.

use nem_core::{
    ComposeAction, ComposeCheck, ComposeFile, ComposeProject, ComposeRun, ComposeSave,
    ComposeSaved, ConnectionState, ContainerAction, ContainerDetail, ContainerGroup, ContainerRun,
    ContainerStats, DirListing, DiskUsage, DockerEvent, EventStoreStatus, EventsPage, EventsQuery,
    ExecTarget, FileContent, ForwardTarget, HostStats, ImageDetail, ImageSummary, ImagesRemoved,
    LogLine, LogsQuery, NetworkConnect, NetworkCreate, NetworkDetail, NetworkSummary,
    NetworksRemoved, PullResult, RegistryLogin, RunResult, ServerId, ServerInfo, ServerProfile,
    VolumeCreate, VolumeDetail, VolumeSummary, VolumeUsage, VolumesRemoved, group_by_compose,
    is_valid_volume_name, normalize_registry,
};
use nem_docker::{DockerError, RegistryAuth};
use nem_remote::ProbeReport;
use nem_secrets::SecretString;
use nem_ssh::{AgentKey, PtySize, SshConfigHost};
use serde::Serialize;
use tauri::State;
use tauri::ipc::Channel;

use crate::error::CommandError;
use crate::form::ServerInput;
use crate::forward::ForwardView;
use crate::state::{AppState, SecretStatus};
use crate::terminal::TerminalEvent;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerListItem {
    pub profile: ServerProfile,
    pub connection: ConnectionState,
    pub container_count: Option<u32>,
    /// Dev/demo server: cannot be edited or deleted.
    pub builtin: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerOverview {
    pub profile: ServerProfile,
    pub address: String,
    pub connection: ConnectionState,
    pub info: Option<ServerInfo>,
    pub builtin: bool,
    /// See `Backend::host_key_verified`; `None` while not connected.
    pub host_key_verified: Option<bool>,
}

/// Events listed on the Overview screen.
const RECENT_EVENTS: usize = 12;
/// How long the overview waits for `/info` before calling the server lost.
const OVERVIEW_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[tauri::command]
pub async fn list_servers(state: State<'_, AppState>) -> Result<Vec<ServerListItem>, CommandError> {
    list_servers_impl(&state).await
}

#[tauri::command]
pub async fn server_overview(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<ServerOverview, CommandError> {
    server_overview_impl(&state, &server_id).await
}

#[tauri::command]
pub async fn list_container_groups(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<Vec<ContainerGroup>, CommandError> {
    list_container_groups_impl(&state, &server_id).await
}

#[tauri::command]
pub async fn list_images(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<Vec<ImageSummary>, CommandError> {
    list_images_impl(&state, &server_id).await
}

#[tauri::command]
pub async fn disk_usage(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<DiskUsage, CommandError> {
    disk_usage_impl(&state, &server_id).await
}

#[tauri::command]
pub async fn recent_events(
    state: State<'_, AppState>,
    server_id: ServerId,
    stored: bool,
) -> Result<Vec<DockerEvent>, CommandError> {
    recent_events_impl(&state, &server_id, stored).await
}

#[tauri::command]
pub async fn list_events(
    state: State<'_, AppState>,
    server_id: ServerId,
    query: EventsQuery,
) -> Result<EventsPage, CommandError> {
    list_events_impl(&state, &server_id, query).await
}

#[tauri::command]
pub async fn event_store_status(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<EventStoreStatus, CommandError> {
    event_store_status_impl(&state, &server_id).await
}

#[tauri::command]
pub async fn install_event_store(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<EventStoreStatus, CommandError> {
    install_event_store_impl(&state, &server_id).await
}

#[tauri::command]
pub async fn remove_event_store(
    state: State<'_, AppState>,
    server_id: ServerId,
    delete_events: bool,
) -> Result<(), CommandError> {
    remove_event_store_impl(&state, &server_id, delete_events).await
}

#[tauri::command]
pub async fn host_stats(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<HostStats, CommandError> {
    host_stats_impl(&state, &server_id).await
}

#[tauri::command]
pub async fn container_action(
    state: State<'_, AppState>,
    server_id: ServerId,
    container_id: String,
    action: ContainerAction,
) -> Result<(), CommandError> {
    container_action_impl(&state, &server_id, &container_id, action).await
}

#[tauri::command]
pub async fn run_container(
    state: State<'_, AppState>,
    server_id: ServerId,
    spec: ContainerRun,
) -> Result<RunResult, CommandError> {
    run_container_impl(&state, &server_id, spec).await
}

#[tauri::command]
pub async fn remove_container(
    state: State<'_, AppState>,
    server_id: ServerId,
    container_id: String,
    force: bool,
    volumes: bool,
) -> Result<(), CommandError> {
    state.profile(&server_id)?;
    tracing::info!(server = %server_id, container = %container_id, force, volumes, "remove container");
    Ok(state
        .backend(&server_id)
        .await?
        .remove_container(&container_id, force, volumes)
        .await?)
}

#[tauri::command]
pub async fn inspect_container(
    state: State<'_, AppState>,
    server_id: ServerId,
    container_id: String,
) -> Result<ContainerDetail, CommandError> {
    state.profile(&server_id)?;
    Ok(state
        .backend(&server_id)
        .await?
        .inspect_container(&container_id)
        .await?)
}

#[tauri::command]
pub async fn container_logs(
    state: State<'_, AppState>,
    server_id: ServerId,
    container_id: String,
    query: LogsQuery,
) -> Result<Vec<LogLine>, CommandError> {
    state.profile(&server_id)?;
    Ok(state
        .backend(&server_id)
        .await?
        .container_logs(&container_id, &query)
        .await?)
}

#[tauri::command]
pub async fn container_stats(
    state: State<'_, AppState>,
    server_id: ServerId,
    container_id: String,
) -> Result<ContainerStats, CommandError> {
    state.profile(&server_id)?;
    Ok(state
        .backend(&server_id)
        .await?
        .container_stats(&container_id)
        .await?)
}

#[tauri::command]
pub async fn list_container_files(
    state: State<'_, AppState>,
    server_id: ServerId,
    container_id: String,
    path: String,
) -> Result<DirListing, CommandError> {
    state.profile(&server_id)?;
    Ok(state
        .backend(&server_id)
        .await?
        .list_files(&container_id, &path)
        .await?)
}

#[tauri::command]
pub async fn read_container_file(
    state: State<'_, AppState>,
    server_id: ServerId,
    container_id: String,
    path: String,
) -> Result<FileContent, CommandError> {
    state.profile(&server_id)?;
    Ok(state
        .backend(&server_id)
        .await?
        .read_file(&container_id, &path)
        .await?)
}

#[tauri::command]
pub async fn inspect_image(
    state: State<'_, AppState>,
    server_id: ServerId,
    image: String,
) -> Result<ImageDetail, CommandError> {
    state.profile(&server_id)?;
    Ok(state
        .backend(&server_id)
        .await?
        .inspect_image(&image)
        .await?)
}

#[tauri::command]
pub async fn pull_image(
    state: State<'_, AppState>,
    server_id: ServerId,
    reference: String,
) -> Result<PullResult, CommandError> {
    pull_image_impl(&state, &server_id, &reference).await
}

#[tauri::command]
pub async fn list_registry_logins(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<Vec<RegistryLogin>, CommandError> {
    state.registry_logins(&server_id).await
}

#[tauri::command]
pub async fn registry_login(
    state: State<'_, AppState>,
    server_id: ServerId,
    registry: String,
    username: String,
    password: String,
    save: bool,
) -> Result<RegistryLogin, CommandError> {
    let password = SecretString::new(password);
    registry_login_impl(&state, &server_id, &registry, &username, password, save).await
}

#[tauri::command]
pub async fn registry_logout(
    state: State<'_, AppState>,
    server_id: ServerId,
    registry: String,
) -> Result<(), CommandError> {
    state.registry_logout(&server_id, &registry).await
}

#[tauri::command]
pub async fn list_port_forwards(
    state: State<'_, AppState>,
) -> Result<Vec<ForwardView>, CommandError> {
    state.port_forwards().await
}

#[tauri::command]
pub async fn save_port_forward(
    state: State<'_, AppState>,
    id: Option<u32>,
    server_id: ServerId,
    local_port: u16,
    target: ForwardTarget,
) -> Result<(), CommandError> {
    state
        .save_port_forward(id, &server_id, local_port, target)
        .await
}

#[tauri::command]
pub async fn enable_port_forward(
    state: State<'_, AppState>,
    id: u32,
    enabled: bool,
) -> Result<(), CommandError> {
    state.enable_port_forward(id, enabled).await
}

#[tauri::command]
pub async fn delete_port_forward(state: State<'_, AppState>, id: u32) -> Result<(), CommandError> {
    state.delete_port_forward(id).await
}

#[tauri::command]
pub async fn remove_image(
    state: State<'_, AppState>,
    server_id: ServerId,
    image: String,
    force: bool,
) -> Result<ImagesRemoved, CommandError> {
    remove_image_impl(&state, &server_id, &image, force).await
}

#[tauri::command]
pub async fn prune_images(
    state: State<'_, AppState>,
    server_id: ServerId,
    all: bool,
) -> Result<ImagesRemoved, CommandError> {
    prune_images_impl(&state, &server_id, all).await
}

#[tauri::command]
pub async fn list_volumes(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<Vec<VolumeSummary>, CommandError> {
    list_volumes_impl(&state, &server_id).await
}

#[tauri::command]
pub async fn volume_usage(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<Vec<VolumeUsage>, CommandError> {
    state.profile(&server_id)?;
    Ok(state.backend(&server_id).await?.volume_usage().await?)
}

#[tauri::command]
pub async fn inspect_volume(
    state: State<'_, AppState>,
    server_id: ServerId,
    name: String,
) -> Result<VolumeDetail, CommandError> {
    state.profile(&server_id)?;
    Ok(state
        .backend(&server_id)
        .await?
        .inspect_volume(&name)
        .await?)
}

#[tauri::command]
pub async fn create_volume(
    state: State<'_, AppState>,
    server_id: ServerId,
    spec: VolumeCreate,
) -> Result<VolumeDetail, CommandError> {
    create_volume_impl(&state, &server_id, spec).await
}

#[tauri::command]
pub async fn remove_volume(
    state: State<'_, AppState>,
    server_id: ServerId,
    name: String,
) -> Result<(), CommandError> {
    remove_volume_impl(&state, &server_id, &name).await
}

#[tauri::command]
pub async fn prune_volumes(
    state: State<'_, AppState>,
    server_id: ServerId,
    all: bool,
) -> Result<VolumesRemoved, CommandError> {
    prune_volumes_impl(&state, &server_id, all).await
}

#[tauri::command]
pub async fn list_networks(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<Vec<NetworkSummary>, CommandError> {
    list_networks_impl(&state, &server_id).await
}

#[tauri::command]
pub async fn inspect_network(
    state: State<'_, AppState>,
    server_id: ServerId,
    network: String,
) -> Result<NetworkDetail, CommandError> {
    state.profile(&server_id)?;
    Ok(state
        .backend(&server_id)
        .await?
        .inspect_network(&network)
        .await?)
}

#[tauri::command]
pub async fn create_network(
    state: State<'_, AppState>,
    server_id: ServerId,
    spec: NetworkCreate,
) -> Result<NetworkDetail, CommandError> {
    create_network_impl(&state, &server_id, spec).await
}

#[tauri::command]
pub async fn remove_network(
    state: State<'_, AppState>,
    server_id: ServerId,
    network: String,
) -> Result<(), CommandError> {
    remove_network_impl(&state, &server_id, &network).await
}

#[tauri::command]
pub async fn connect_network(
    state: State<'_, AppState>,
    server_id: ServerId,
    network: String,
    spec: NetworkConnect,
) -> Result<(), CommandError> {
    connect_network_impl(&state, &server_id, &network, spec).await
}

#[tauri::command]
pub async fn disconnect_network(
    state: State<'_, AppState>,
    server_id: ServerId,
    network: String,
    container: String,
    force: bool,
) -> Result<(), CommandError> {
    state.profile(&server_id)?;
    tracing::info!(server = %server_id, network, container, force, "disconnect network");
    Ok(state
        .backend(&server_id)
        .await?
        .disconnect_network(&network, &container, force)
        .await?)
}

#[tauri::command]
pub async fn prune_networks(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<NetworksRemoved, CommandError> {
    state.profile(&server_id)?;
    tracing::info!(server = %server_id, "prune networks");
    Ok(state.backend(&server_id).await?.prune_networks().await?)
}

/// Largest file the editor sends back (the same cap as when reading).
const MAX_COMPOSE_FILE: usize = 1024 * 1024;

#[tauri::command]
pub async fn list_compose_files(
    state: State<'_, AppState>,
    server_id: ServerId,
    project: ComposeProject,
) -> Result<Vec<ComposeFile>, CommandError> {
    state.profile(&server_id)?;
    state
        .backend(&server_id)
        .await?
        .compose_files(&project)
        .await
}

#[tauri::command]
pub async fn check_compose_file(
    state: State<'_, AppState>,
    server_id: ServerId,
    project: ComposeProject,
    path: String,
    content: String,
) -> Result<ComposeCheck, CommandError> {
    state.profile(&server_id)?;
    if content.len() > MAX_COMPOSE_FILE {
        return Err(CommandError::invalid("content", "file too large"));
    }
    state
        .backend(&server_id)
        .await?
        .compose_check(&project, &path, &content)
        .await
}

#[tauri::command]
pub async fn save_compose_file(
    state: State<'_, AppState>,
    server_id: ServerId,
    project: ComposeProject,
    save: ComposeSave,
) -> Result<ComposeSaved, CommandError> {
    save_compose_file_impl(&state, &server_id, &project, &save).await
}

pub(crate) async fn save_compose_file_impl(
    state: &AppState,
    server_id: &ServerId,
    project: &ComposeProject,
    save: &ComposeSave,
) -> Result<ComposeSaved, CommandError> {
    state.profile(server_id)?;
    if save.content.len() > MAX_COMPOSE_FILE {
        return Err(CommandError::invalid("content", "file too large"));
    }
    tracing::info!(server = %server_id, project = %project.name, path = %save.path, "save compose file");
    state
        .backend(server_id)
        .await?
        .compose_save(project, save)
        .await
}

#[tauri::command]
pub async fn run_compose(
    state: State<'_, AppState>,
    server_id: ServerId,
    project: ComposeProject,
    action: ComposeAction,
) -> Result<ComposeRun, CommandError> {
    state.profile(&server_id)?;
    tracing::info!(server = %server_id, project = %project.name, ?action, "compose");
    state
        .backend(&server_id)
        .await?
        .compose_run(&project, action)
        .await
}

#[tauri::command]
pub async fn connect_server(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<ServerOverview, CommandError> {
    state.connect(&server_id).await?;
    server_overview_impl(&state, &server_id).await
}

#[tauri::command]
pub async fn disconnect_server(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<(), CommandError> {
    state.profile(&server_id)?;
    state.disconnect(&server_id).await;
    Ok(())
}

#[tauri::command]
pub async fn test_connection(
    state: State<'_, AppState>,
    input: ServerInput,
) -> Result<ProbeReport, CommandError> {
    state.probe(&input).await
}

#[tauri::command]
pub async fn save_server(
    state: State<'_, AppState>,
    input: ServerInput,
) -> Result<ServerProfile, CommandError> {
    state.save(&input).await
}

#[tauri::command]
pub async fn delete_server(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<(), CommandError> {
    state.delete(&server_id).await
}

#[tauri::command]
pub async fn trust_host_key(
    state: State<'_, AppState>,
    server_id: ServerId,
    fingerprint: String,
) -> Result<(), CommandError> {
    state.profile(&server_id)?;
    state.trust_host_key(&server_id, &fingerprint).await
}

#[tauri::command]
pub async fn server_secret_status(
    state: State<'_, AppState>,
    server_id: Option<ServerId>,
) -> Result<SecretStatus, CommandError> {
    state.secret_status(server_id.as_ref()).await
}

#[tauri::command]
pub async fn list_agent_keys() -> Result<Vec<AgentKey>, CommandError> {
    nem_ssh::list_agent_keys()
        .await
        .map_err(|e| CommandError::new("agentUnavailable", e))
}

#[tauri::command]
pub async fn import_ssh_config() -> Result<Vec<SshConfigHost>, CommandError> {
    tauri::async_runtime::spawn_blocking(nem_ssh::read_user_ssh_config)
        .await
        .map_err(|e| CommandError::new("sshConfig", e.to_string()))?
        .map_err(|e| CommandError::new("sshConfig", e.to_string()))
}

/// Opens an SSH terminal on a connected server, or a shell in one of its
/// containers when `exec` is given; its output arrives on `on_event`. Returns the terminal id for the calls below.
#[tauri::command]
pub async fn open_terminal(
    state: State<'_, AppState>,
    server_id: ServerId,
    exec: Option<ExecTarget>,
    cols: u16,
    rows: u16,
    on_event: Channel<TerminalEvent>,
) -> Result<String, CommandError> {
    state.profile(&server_id)?;
    let backend = state.backend(&server_id).await?;
    state
        .terminals
        .open(
            &server_id,
            &backend,
            exec.as_ref(),
            PtySize::clamped(cols, rows),
            move |event| on_event.send(event).is_ok(),
        )
        .await
}

#[tauri::command]
pub fn terminal_input(
    state: State<'_, AppState>,
    terminal_id: String,
    data: String,
) -> Result<(), CommandError> {
    state.terminals.input(&terminal_id, data)
}

#[tauri::command]
pub fn terminal_resize(
    state: State<'_, AppState>,
    terminal_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), CommandError> {
    state
        .terminals
        .resize(&terminal_id, PtySize::clamped(cols, rows))
}

#[tauri::command]
pub fn close_terminal(state: State<'_, AppState>, terminal_id: String) {
    state.terminals.close(&terminal_id);
}

// The `_impl` functions take plain references so they can be unit-tested
// without a Tauri runtime.

async fn list_servers_impl(state: &AppState) -> Result<Vec<ServerListItem>, CommandError> {
    let mut out = Vec::new();
    for profile in state.profiles()? {
        let connection = state.connection(&profile.id).await;
        let container_count = match connection {
            ConnectionState::Connected { .. } => state.container_count(&profile.id).await,
            _ => None,
        };
        out.push(ServerListItem {
            builtin: state.is_builtin(&profile.id),
            profile,
            connection,
            container_count,
        });
    }
    Ok(out)
}

async fn server_overview_impl(
    state: &AppState,
    id: &ServerId,
) -> Result<ServerOverview, CommandError> {
    let profile = state.profile(id)?;
    let (info, host_key_verified) = match state.backend(id).await {
        Ok(backend) => {
            // A host that went away without closing the SSH session would
            // otherwise hold the overview (and its Edit button) for the full
            // HTTP timeout, then fail it outright.
            match tokio::time::timeout(OVERVIEW_TIMEOUT, backend.server_info()).await {
                Ok(Ok(info)) => {
                    state.set_container_count(id, info.containers_total).await;
                    (Some(info), backend.host_key_verified())
                }
                Ok(Err(DockerError::Transport(message))) => {
                    state.connection_lost(id, &backend, &message).await;
                    (None, None)
                }
                Ok(Err(e)) => return Err(e.into()),
                Err(_) => {
                    state
                        .connection_lost(id, &backend, "the server stopped responding")
                        .await;
                    (None, None)
                }
            }
        }
        Err(_) => (None, None),
    };
    Ok(ServerOverview {
        address: profile.address(),
        connection: state.connection(id).await,
        builtin: state.is_builtin(id),
        profile,
        info,
        host_key_verified,
    })
}

async fn list_container_groups_impl(
    state: &AppState,
    id: &ServerId,
) -> Result<Vec<ContainerGroup>, CommandError> {
    state.profile(id)?;
    let containers = state.backend(id).await?.list_containers(true).await?;
    state.set_container_count(id, containers.len() as u32).await;
    Ok(group_by_compose(containers))
}

async fn list_images_impl(
    state: &AppState,
    id: &ServerId,
) -> Result<Vec<ImageSummary>, CommandError> {
    state.profile(id)?;
    let backend = state.backend(id).await?;
    let mut images = backend.list_images().await?;
    // `/images/json` does not count containers (always -1): count them
    // from the container list, which names each one's image id.
    if images.iter().any(|i| i.containers.is_none()) {
        let containers = backend.list_containers(true).await?;
        for image in &mut images {
            let n = containers.iter().filter(|c| c.image_id == image.id).count();
            image.containers.get_or_insert(n as u32);
        }
    }
    images.sort_by_key(|i| std::cmp::Reverse(i.created));
    Ok(images)
}

async fn pull_image_impl(
    state: &AppState,
    id: &ServerId,
    reference: &str,
) -> Result<PullResult, CommandError> {
    state.profile(id)?;
    let reference = reference.trim();
    tracing::info!(server = %id, reference, "pull image");
    let backend = state.backend(id).await?;
    let auth = state.registry_auth(id, reference).await?;
    Ok(backend.pull_image(reference, auth.as_ref()).await?)
}

async fn registry_login_impl(
    state: &AppState,
    id: &ServerId,
    registry: &str,
    username: &str,
    password: SecretString,
    save: bool,
) -> Result<RegistryLogin, CommandError> {
    let registry = normalize_registry(registry)
        .ok_or_else(|| CommandError::invalid("registry", "not a registry host"))?;
    let username = username.trim().to_owned();
    if username.is_empty() || username.contains(char::is_control) {
        return Err(CommandError::invalid("username", "user name is required"));
    }
    if password.is_empty() {
        return Err(CommandError::invalid("password", "password is required"));
    }
    let auth = RegistryAuth {
        registry,
        username,
        password,
    };
    state.registry_login(id, auth, save).await
}

async fn remove_image_impl(
    state: &AppState,
    id: &ServerId,
    image: &str,
    force: bool,
) -> Result<ImagesRemoved, CommandError> {
    state.profile(id)?;
    tracing::info!(server = %id, image, force, "remove image");
    Ok(state.backend(id).await?.remove_image(image, force).await?)
}

async fn prune_images_impl(
    state: &AppState,
    id: &ServerId,
    all: bool,
) -> Result<ImagesRemoved, CommandError> {
    state.profile(id)?;
    tracing::info!(server = %id, all, "prune images");
    Ok(state.backend(id).await?.prune_images(all).await?)
}

async fn list_volumes_impl(
    state: &AppState,
    id: &ServerId,
) -> Result<Vec<VolumeSummary>, CommandError> {
    state.profile(id)?;
    let mut volumes = state.backend(id).await?.list_volumes().await?;
    volumes.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(volumes)
}

/// Trims the form; an empty name or driver means "let the daemon pick".
fn clean_volume_spec(spec: VolumeCreate) -> Result<VolumeCreate, CommandError> {
    let some = |s: Option<String>| s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let name = some(spec.name);
    if let Some(n) = &name
        && !is_valid_volume_name(n)
    {
        return Err(CommandError::invalid(
            "name",
            format!("invalid volume name {n:?}"),
        ));
    }
    let driver = some(spec.driver);
    if driver
        .as_deref()
        .is_some_and(|d| d.chars().any(char::is_whitespace))
    {
        return Err(CommandError::invalid("driver", "invalid driver name"));
    }
    let clean = |m: std::collections::BTreeMap<String, String>, field| {
        m.into_iter()
            .map(|(k, v)| {
                let k = k.trim().to_owned();
                if k.is_empty() {
                    Err(CommandError::invalid(field, "empty key"))
                } else {
                    Ok((k, v.trim().to_owned()))
                }
            })
            .collect::<Result<_, _>>()
    };
    Ok(VolumeCreate {
        name,
        driver,
        labels: clean(spec.labels, "labels")?,
        driver_opts: clean(spec.driver_opts, "driverOpts")?,
    })
}

async fn create_volume_impl(
    state: &AppState,
    id: &ServerId,
    spec: VolumeCreate,
) -> Result<VolumeDetail, CommandError> {
    state.profile(id)?;
    let spec = clean_volume_spec(spec)?;
    tracing::info!(server = %id, name = ?spec.name, driver = ?spec.driver, "create volume");
    Ok(state.backend(id).await?.create_volume(&spec).await?)
}

async fn remove_volume_impl(
    state: &AppState,
    id: &ServerId,
    name: &str,
) -> Result<(), CommandError> {
    state.profile(id)?;
    tracing::info!(server = %id, name, "remove volume");
    Ok(state.backend(id).await?.remove_volume(name).await?)
}

async fn prune_volumes_impl(
    state: &AppState,
    id: &ServerId,
    all: bool,
) -> Result<VolumesRemoved, CommandError> {
    state.profile(id)?;
    tracing::info!(server = %id, all, "prune volumes");
    Ok(state.backend(id).await?.prune_volumes(all).await?)
}

async fn list_networks_impl(
    state: &AppState,
    id: &ServerId,
) -> Result<Vec<NetworkSummary>, CommandError> {
    state.profile(id)?;
    let mut networks = state.backend(id).await?.list_networks().await?;
    networks.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(networks)
}

fn trimmed(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn clean_map(
    m: std::collections::BTreeMap<String, String>,
    field: &'static str,
) -> Result<std::collections::BTreeMap<String, String>, CommandError> {
    m.into_iter()
        .map(|(k, v)| {
            let k = k.trim().to_owned();
            if k.is_empty() {
                Err(CommandError::invalid(field, "empty key"))
            } else {
                Ok((k, v.trim().to_owned()))
            }
        })
        .collect()
}

/// Checks the form before the daemon sees it, so mistakes come back on the
/// right field: subnet, gateway and range must agree with each other.
fn clean_network_spec(spec: NetworkCreate) -> Result<NetworkCreate, CommandError> {
    use nem_core::network::{cidr_contains, is_block_start};
    let name = spec.name.trim().to_owned();
    if !nem_core::is_valid_network_ref(&name) {
        return Err(CommandError::invalid(
            "name",
            format!("invalid network name {name:?}"),
        ));
    }
    let driver = trimmed(spec.driver);
    if driver
        .as_deref()
        .is_some_and(|d| d.chars().any(char::is_whitespace))
    {
        return Err(CommandError::invalid("driver", "invalid driver name"));
    }
    let subnet = trimmed(spec.subnet);
    let gateway = trimmed(spec.gateway);
    let ip_range = trimmed(spec.ip_range);
    let block = match &subnet {
        Some(s) => {
            let (addr, prefix) = nem_core::parse_cidr(s)
                .ok_or_else(|| CommandError::invalid("subnet", format!("invalid subnet {s:?}")))?;
            if !is_block_start(addr, prefix) {
                return Err(CommandError::invalid(
                    "subnet",
                    format!("{s} is an address inside a subnet, not a subnet"),
                ));
            }
            if addr.is_ipv6() && !spec.ipv6 {
                return Err(CommandError::invalid(
                    "subnet",
                    "an IPv6 subnet needs IPv6 turned on",
                ));
            }
            Some((addr, prefix))
        }
        None if gateway.is_some() || ip_range.is_some() => {
            let field = if gateway.is_some() {
                "gateway"
            } else {
                "ipRange"
            };
            return Err(CommandError::invalid(field, "set a subnet first"));
        }
        None => None,
    };
    if let (Some(g), Some((net, prefix))) = (&gateway, block) {
        let ip: std::net::IpAddr = g
            .parse()
            .map_err(|_| CommandError::invalid("gateway", format!("invalid address {g:?}")))?;
        if !cidr_contains(net, prefix, ip) {
            return Err(CommandError::invalid(
                "gateway",
                format!(
                    "{g} is not inside {}",
                    subnet.as_deref().unwrap_or_default()
                ),
            ));
        }
    }
    if let (Some(r), Some((net, prefix))) = (&ip_range, block) {
        let inside = nem_core::parse_cidr(r)
            .is_some_and(|(a, p)| p >= prefix && cidr_contains(net, prefix, a));
        if !inside {
            return Err(CommandError::invalid(
                "ipRange",
                format!("{r} is not a block inside the subnet"),
            ));
        }
    }
    Ok(NetworkCreate {
        name,
        driver,
        subnet,
        gateway,
        ip_range,
        labels: clean_map(spec.labels, "labels")?,
        options: clean_map(spec.options, "options")?,
        ..spec
    })
}

async fn create_network_impl(
    state: &AppState,
    id: &ServerId,
    spec: NetworkCreate,
) -> Result<NetworkDetail, CommandError> {
    state.profile(id)?;
    let spec = clean_network_spec(spec)?;
    tracing::info!(server = %id, name = spec.name, driver = ?spec.driver, subnet = ?spec.subnet, "create network");
    Ok(state.backend(id).await?.create_network(&spec).await?)
}

async fn remove_network_impl(
    state: &AppState,
    id: &ServerId,
    network: &str,
) -> Result<(), CommandError> {
    state.profile(id)?;
    tracing::info!(server = %id, network, "remove network");
    Ok(state.backend(id).await?.remove_network(network).await?)
}

async fn connect_network_impl(
    state: &AppState,
    id: &ServerId,
    network: &str,
    spec: NetworkConnect,
) -> Result<(), CommandError> {
    state.profile(id)?;
    let container = spec.container.trim().to_owned();
    if !nem_core::is_valid_container_ref(&container) {
        return Err(CommandError::invalid("container", "pick a container"));
    }
    let aliases: Vec<String> = spec
        .aliases
        .iter()
        .map(|a| a.trim().to_owned())
        .filter(|a| !a.is_empty())
        .collect();
    if let Some(bad) = aliases.iter().find(|a| !nem_core::is_valid_alias(a)) {
        return Err(CommandError::invalid(
            "aliases",
            format!("invalid alias {bad:?}"),
        ));
    }
    let ipv4 = trimmed(spec.ipv4);
    if let Some(ip) = &ipv4
        && nem_core::network::parse_ipv4(ip).is_none()
    {
        return Err(CommandError::invalid(
            "ipv4",
            format!("invalid IPv4 address {ip:?}"),
        ));
    }
    tracing::info!(server = %id, network, container, "connect network");
    let spec = NetworkConnect {
        container,
        aliases,
        ipv4,
    };
    Ok(state
        .backend(id)
        .await?
        .connect_network(network, &spec)
        .await?)
}

/// Trims the form and drops empty fields, then checks what is left.
/// Variables keep their values as typed: spaces may matter there.
fn clean_run_spec(spec: ContainerRun) -> Result<ContainerRun, CommandError> {
    let spec = ContainerRun {
        image: spec.image.trim().to_owned(),
        name: trimmed(spec.name),
        network: trimmed(spec.network),
        user: trimmed(spec.user),
        working_dir: trimmed(spec.working_dir),
        labels: clean_map(spec.labels, "labels")?,
        ..spec
    };
    spec.validate()
        .map_err(|(field, message)| CommandError::invalid(field, message))?;
    Ok(spec)
}

async fn run_container_impl(
    state: &AppState,
    id: &ServerId,
    spec: ContainerRun,
) -> Result<RunResult, CommandError> {
    state.profile(id)?;
    let spec = clean_run_spec(spec)?;
    // Not the whole spec: variables and commands may hold secrets.
    tracing::info!(server = %id, image = spec.image, name = ?spec.name, "run container");
    let backend = state.backend(id).await?;
    let auth = state.registry_auth(id, &spec.image).await?;
    Ok(backend.run_container(&spec, auth.as_ref()).await?)
}

async fn disk_usage_impl(state: &AppState, id: &ServerId) -> Result<DiskUsage, CommandError> {
    state.profile(id)?;
    Ok(state.backend(id).await?.disk_usage().await?)
}

async fn recent_events_impl(
    state: &AppState,
    id: &ServerId,
    stored: bool,
) -> Result<Vec<DockerEvent>, CommandError> {
    state.profile(id)?;
    Ok(state
        .backend(id)
        .await?
        .recent_events(RECENT_EVENTS, stored)
        .await?)
}

async fn list_events_impl(
    state: &AppState,
    id: &ServerId,
    query: EventsQuery,
) -> Result<EventsPage, CommandError> {
    state.profile(id)?;
    Ok(state.backend(id).await?.list_events(&query).await?)
}

async fn event_store_status_impl(
    state: &AppState,
    id: &ServerId,
) -> Result<EventStoreStatus, CommandError> {
    state.profile(id)?;
    Ok(state.backend(id).await?.event_store_status().await?)
}

async fn install_event_store_impl(
    state: &AppState,
    id: &ServerId,
) -> Result<EventStoreStatus, CommandError> {
    state.profile(id)?;
    tracing::info!(server = %id, "install event store");
    Ok(state.backend(id).await?.install_event_store().await?)
}

async fn remove_event_store_impl(
    state: &AppState,
    id: &ServerId,
    delete_events: bool,
) -> Result<(), CommandError> {
    state.profile(id)?;
    tracing::info!(server = %id, delete_events, "remove event store");
    Ok(state
        .backend(id)
        .await?
        .remove_event_store(delete_events)
        .await?)
}

async fn container_action_impl(
    state: &AppState,
    id: &ServerId,
    container: &str,
    action: ContainerAction,
) -> Result<(), CommandError> {
    state.profile(id)?;
    tracing::info!(server = %id, container, ?action, "container action");
    Ok(state
        .backend(id)
        .await?
        .container_action(container, action)
        .await?)
}

async fn host_stats_impl(state: &AppState, id: &ServerId) -> Result<HostStats, CommandError> {
    state.profile(id)?;
    state.backend(id).await?.host_stats().await
}

#[cfg(test)]
mod tests {
    use nem_core::{AuthMethod, TransportPreference};

    use super::*;
    use crate::state::{DEV_SERVER_ID, Options};

    fn demo() -> AppState {
        AppState::for_tests(Options {
            demo: true,
            dev_test_server: false,
        })
    }

    fn input(name: &str) -> ServerInput {
        ServerInput {
            id: None,
            name: name.into(),
            group: "Lab".into(),
            host: "127.0.0.1".into(),
            port: 2222,
            user: "deploy".into(),
            auth: AuthMethod::Password,
            proxy_jump: None,
            transport: TransportPreference::Auto,
            docker_socket: String::new(),
            production: false,
            allow_sudo: false,
            secret: Some(nem_secrets::SecretString::new("pw".into())),
            save_secret: true,
            clear_secret: false,
            trusted_host_key: Some("SHA256:abc".into()),
        }
    }

    #[tokio::test]
    async fn demo_state_answers_every_command() {
        let state = demo();

        let servers = list_servers_impl(&state).await.unwrap();
        let api = servers
            .iter()
            .find(|s| s.profile.id.as_str() == "prod-api-01")
            .unwrap();
        assert_eq!(api.container_count, Some(7));
        assert!(api.builtin);

        let id = ServerId::new("prod-api-01");
        let overview = server_overview_impl(&state, &id).await.unwrap();
        assert_eq!(overview.address, "deploy@10.0.1.12:22");

        let groups = list_container_groups_impl(&state, &id).await.unwrap();
        let names: Vec<_> = groups.iter().map(|g| g.project.as_deref()).collect();
        assert_eq!(names, [Some("monitoring"), Some("shop-api"), None]);

        assert_eq!(
            overview.host_key_verified, None,
            "sample data has no host key"
        );
        let images = list_images_impl(&state, &id).await.unwrap();
        assert_eq!(images.iter().filter(|i| i.is_dangling()).count(), 5);
        let df = disk_usage_impl(&state, &id).await.unwrap();
        assert!(df.reclaimable() > 0 && df.reclaimable() < df.total());
        let events = recent_events_impl(&state, &id, false).await.unwrap();
        assert!(
            events.windows(2).all(|w| w[0].time >= w[1].time),
            "newest first"
        );
        let page = list_events_impl(
            &state,
            &id,
            EventsQuery {
                window_secs: Some(48 * 3600),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(page.events.len() >= events.len());
        assert!(page.events.iter().any(|e| e.kind == "network"));
        assert!(page.events.iter().any(|e| e.kind == "volume"));
        let only_volumes = list_events_impl(
            &state,
            &id,
            EventsQuery {
                window_secs: Some(48 * 3600),
                kinds: vec!["volume".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!only_volumes.events.is_empty());
        assert!(only_volumes.events.iter().all(|e| e.kind == "volume"));
        let host = host_stats_impl(&state, &id).await.unwrap();
        assert_eq!(host.cpu_percent, Some(34.0));
    }

    #[tokio::test]
    async fn container_actions_on_a_demo_server() {
        let state = demo();
        let id = ServerId::new("prod-db-01");
        container_action_impl(&state, &id, "prod-db-app-1", ContainerAction::Stop)
            .await
            .unwrap();
        let groups = list_container_groups_impl(&state, &id).await.unwrap();
        assert_eq!(groups[0].running, 0);

        let err = container_action_impl(&state, &id, "prod-db-app-1", ContainerAction::Pause)
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerConflict");
        let err = container_action_impl(&state, &id, "nope", ContainerAction::Start)
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerNotFound");
        let err = container_action_impl(&state, &id, "../x", ContainerAction::Start)
            .await
            .unwrap_err();
        assert_eq!(err.code, "docker");
    }

    #[tokio::test]
    async fn image_commands_on_a_demo_server() {
        let state = demo();
        let id = ServerId::new("prod-api-01");
        let images = list_images_impl(&state, &id).await.unwrap();
        assert!(images.iter().all(|i| i.containers.is_some()));
        assert!(
            images.windows(2).all(|w| w[0].created >= w[1].created),
            "newest first"
        );

        let err = remove_image_impl(&state, &id, "nginx:1.27", false)
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerConflict");
        let err = remove_image_impl(&state, &id, "../containers/x", false)
            .await
            .unwrap_err();
        assert_eq!(err.code, "docker");
        let err = pull_image_impl(&state, &id, "nginx:nope")
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerNotFound");
        let pulled = pull_image_impl(&state, &id, " traefik:v3.2 ")
            .await
            .unwrap();
        assert_eq!(pulled.reference, "traefik:v3.2");

        let pruned = prune_images_impl(&state, &id, false).await.unwrap();
        assert_eq!(pruned.deleted.len(), 5);
        let after = list_images_impl(&state, &id).await.unwrap();
        assert_eq!(after.len(), images.len() + 1 - 5);
        let overview = server_overview_impl(&state, &id).await.unwrap();
        assert_eq!(overview.info.unwrap().images as usize, after.len());
    }

    #[tokio::test]
    async fn registry_logins_on_a_demo_server() {
        let state = demo();
        let id = ServerId::new("prod-api-01");
        let image = "ghcr.io/private/app:1";
        let err = pull_image_impl(&state, &id, image).await.unwrap_err();
        assert_eq!(err.code, "registryAuth");

        let login = |registry: &'static str, password: &str| {
            let password = SecretString::new(password.into());
            registry_login_impl(&state, &id, registry, " me ", password, true)
        };
        let err = login("not a host", "x").await.unwrap_err();
        assert_eq!((err.code, err.field), ("invalid", Some("registry")));
        assert_eq!(
            login("ghcr.io", "").await.unwrap_err().field,
            Some("password")
        );
        let err = login("ghcr.io", "wrong").await.unwrap_err();
        assert_eq!(err.code, "registryLoginFailed");
        assert!(state.registry_logins(&id).await.unwrap().is_empty());

        // A login elsewhere is not used for this image.
        login("https://index.docker.io/v1/", "pw").await.unwrap();
        let err = pull_image_impl(&state, &id, image).await.unwrap_err();
        assert_eq!(err.code, "registryAuth");

        let made = login("https://GHCR.io/", "pw").await.unwrap();
        assert_eq!((&*made.registry, &*made.username), ("ghcr.io", "me"));
        assert!(!made.saved, "sample servers never write to the keychain");
        pull_image_impl(&state, &id, image).await.unwrap();
        let other = ServerId::new("prod-db-01");
        assert!(state.registry_logins(&other).await.unwrap().is_empty());

        state.registry_logout(&id, "ghcr.io").await.unwrap();
        let left = state.registry_logins(&id).await.unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].registry, "docker.io");
    }

    /// A private registry on the test host: refused, wrong login, saved
    /// login, pull, run, delete.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn registry_login_against_local_test_server() {
        const IMAGE: &str = "127.0.0.1:5055/private/app:1";
        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.expect("connect");
        let backend = state.backend(&id).await.unwrap();
        // User "tester", password "s3cret"; pushed with a throwaway config.
        let out = backend_exec(
            &backend,
            r#"set -e; docker rm -fv nem-test-registry >/dev/null 2>&1 || true
docker pull -q alpine:3 >/dev/null
docker run -d --name nem-test-registry -p 127.0.0.1:5055:5000 \
  -e REGISTRY_AUTH=htpasswd -e REGISTRY_AUTH_HTPASSWD_REALM=test -e REGISTRY_AUTH_HTPASSWD_PATH=/htpasswd \
  --entrypoint sh registry:2 -c 'echo "$0" > /htpasswd; exec registry serve /etc/docker/registry/config.yml' 'tester:$2y$05$cV4IxenOqp/Qvf1hKUQE4OERQ9SPVDqMIXvHVcgxSR.mHTQuWnBSu' >/dev/null
export DOCKER_CONFIG=$(mktemp -d)
for i in 1 2 3 4 5 6 7 8 9 10; do
  echo s3cret | docker login -u tester --password-stdin 127.0.0.1:5055 >/dev/null 2>&1 && break; sleep 1
done
docker tag alpine:3 127.0.0.1:5055/private/app:1
docker push -q 127.0.0.1:5055/private/app:1 >/dev/null
docker rmi 127.0.0.1:5055/private/app:1 >/dev/null
rm -rf "$DOCKER_CONFIG"; echo ready"#,
        )
        .await;
        assert!(out.trim_end().ends_with("ready"), "{out}");

        let login = |password: &str| {
            let password = SecretString::new(password.into());
            registry_login_impl(&state, &id, "127.0.0.1:5055", "tester", password, true)
        };
        let refused = pull_image_impl(&state, &id, IMAGE).await.unwrap_err();
        let wrong = login("nope").await.unwrap_err();
        let made = login("s3cret").await.unwrap();
        let pulled = pull_image_impl(&state, &id, IMAGE).await;
        let _ = remove_image_impl(&state, &id, IMAGE, true).await;
        let spec = ContainerRun {
            image: IMAGE.into(),
            command: vec!["true".into()],
            auto_remove: true,
            ..Default::default()
        };
        let ran = run_container_impl(&state, &id, spec).await;
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let _ = remove_image_impl(&state, &id, IMAGE, true).await;
        state.registry_logout(&id, "127.0.0.1:5055").await.unwrap();
        let after = pull_image_impl(&state, &id, IMAGE).await.unwrap_err();
        backend_exec(&backend, "docker rm -fv nem-test-registry").await;

        assert_eq!(refused.code, "registryAuth", "{}", refused.message);
        assert_eq!(wrong.code, "registryLoginFailed", "{}", wrong.message);
        assert!(made.saved);
        pulled.unwrap();
        ran.unwrap();
        assert_eq!(after.code, "registryAuth", "{}", after.message);
    }

    #[tokio::test]
    async fn run_command_on_a_demo_server() {
        let state = demo();
        let id = ServerId::new("prod-api-01");
        let spec = ContainerRun {
            image: " httpd:2.4 ".into(),
            name: Some("  ".into()),
            env: vec!["A= x ".into()],
            ..Default::default()
        };
        // Not on the host yet: pulled first.
        let made = run_container_impl(&state, &id, spec.clone()).await.unwrap();
        assert!(!made.name.is_empty());
        let images = list_images_impl(&state, &id).await.unwrap();
        assert!(images.iter().any(|i| i.tags == ["httpd:2.4"]));
        let c = state.backend(&id).await.unwrap();
        let c = c.inspect_container(&made.id).await.unwrap();
        assert_eq!(c.env, ["A= x "], "values stay as typed");

        let bad = ContainerRun {
            env: vec!["no-equals".into()],
            ..spec
        };
        let err = run_container_impl(&state, &id, bad).await.unwrap_err();
        assert_eq!((err.code, err.field), ("invalid", Some("env")));
    }

    #[tokio::test]
    async fn volume_commands_on_a_demo_server() {
        let state = demo();
        let id = ServerId::new("prod-api-01");
        let vols = list_volumes_impl(&state, &id).await.unwrap();
        assert!(vols.windows(2).all(|w| w[0].name <= w[1].name), "by name");

        let err = remove_volume_impl(&state, &id, "shop-api_uploads")
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerConflict");
        let err = remove_volume_impl(&state, &id, "../x").await.unwrap_err();
        assert_eq!(err.code, "docker");

        let bad = VolumeCreate {
            name: Some("has space".into()),
            ..Default::default()
        };
        let err = create_volume_impl(&state, &id, bad).await.unwrap_err();
        assert_eq!((err.code, err.field), ("invalid", Some("name")));
        let mut spec = VolumeCreate {
            name: Some("  media ".into()),
            driver: Some(" ".into()),
            ..Default::default()
        };
        spec.labels.insert(" team ".into(), " web ".into());
        let made = create_volume_impl(&state, &id, spec).await.unwrap();
        assert_eq!(made.volume.name, "media");
        assert_eq!(made.volume.driver, "local");
        assert_eq!(made.volume.labels["team"], "web");

        remove_volume_impl(&state, &id, "media").await.unwrap();
        let pruned = prune_volumes_impl(&state, &id, false).await.unwrap();
        assert_eq!(pruned.deleted.len(), 2);
        let after = list_volumes_impl(&state, &id).await.unwrap();
        assert_eq!(after.len(), vols.len() - 2);
    }

    /// The Compose project of a group, as the UI builds it.
    fn project_of(groups: &[ContainerGroup], name: &str) -> ComposeProject {
        let g = groups
            .iter()
            .find(|g| g.project.as_deref() == Some(name))
            .expect("project listed");
        ComposeProject {
            name: name.into(),
            working_dir: g.working_dir.clone().expect("working dir label"),
            config_files: g.config_files.clone(),
        }
    }

    #[tokio::test]
    async fn compose_commands_on_a_demo_server() {
        let state = demo();
        let id = ServerId::new("prod-api-01");
        let groups = list_container_groups_impl(&state, &id).await.unwrap();
        let project = project_of(&groups, "shop-api");
        assert_eq!(project.config_files, ["/srv/shop-api/docker-compose.yml"]);
        let backend = state.backend(&id).await.unwrap();
        let files = backend.compose_files(&project).await.unwrap();
        let compose = &files[0];

        // Outside the project, or a name that is not a Compose name.
        let err = backend
            .compose_check(&project, "/etc/hosts", "x")
            .await
            .unwrap_err();
        assert_eq!(err.code, "composeNotEditable");
        let odd = ComposeProject {
            name: "x; rm -rf /".into(),
            ..project.clone()
        };
        assert_eq!(
            backend.compose_files(&odd).await.unwrap_err().code,
            "composeNotEditable"
        );

        let bad = ComposeSave {
            path: compose.path.clone(),
            content: "services:\n\tapi: {}\n".into(),
            base_version: compose.version.clone(),
        };
        let err = save_compose_file_impl(&state, &id, &project, &bad)
            .await
            .unwrap_err();
        assert_eq!(err.code, "composeInvalid");
        assert!(err.message.starts_with("yaml: line 2"), "{}", err.message);

        let stale = ComposeSave {
            content: format!("{}# note\n", compose.content),
            base_version: "old".into(),
            ..bad.clone()
        };
        let err = save_compose_file_impl(&state, &id, &project, &stale)
            .await
            .unwrap_err();
        assert_eq!(err.code, "composeChanged");

        let saved = save_compose_file_impl(
            &state,
            &id,
            &project,
            &ComposeSave {
                base_version: compose.version.clone(),
                ..stale
            },
        )
        .await
        .unwrap();
        assert!(saved.backup.is_some());

        let run = backend
            .compose_run(&project, ComposeAction::Stop)
            .await
            .unwrap();
        assert!(run.ok);
        assert_eq!(run.command, "docker compose stop");
    }

    #[tokio::test]
    async fn network_commands_on_a_demo_server() {
        let state = demo();
        let id = ServerId::new("prod-api-01");
        let nets = list_networks_impl(&state, &id).await.unwrap();
        assert!(nets.windows(2).all(|w| w[0].name <= w[1].name), "by name");

        let err = remove_network_impl(&state, &id, "bridge")
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerForbidden");
        let err = remove_network_impl(&state, &id, "nope").await.unwrap_err();
        assert_eq!(err.code, "dockerNotFound");

        // Form mistakes come back on the field they are about.
        let field_of = |spec: NetworkCreate| clean_network_spec(spec).unwrap_err().field;
        let base = NetworkCreate {
            name: "  backend ".into(),
            ..Default::default()
        };
        let with = |s: &str, g: Option<&str>, r: Option<&str>| NetworkCreate {
            subnet: Some(s.into()),
            gateway: g.map(Into::into),
            ip_range: r.map(Into::into),
            ..base.clone()
        };
        let named = NetworkCreate {
            name: "a b".into(),
            ..Default::default()
        };
        assert_eq!(field_of(named), Some("name"));
        assert_eq!(field_of(with("10.89.0.5/24", None, None)), Some("subnet"));
        assert_eq!(field_of(with("10.89.0.0/33", None, None)), Some("subnet"));
        assert_eq!(field_of(with("fd00::/64", None, None)), Some("subnet"));
        let gw = with("10.89.0.0/24", Some("10.90.0.1"), None);
        assert_eq!(field_of(gw), Some("gateway"));
        let range = with("10.89.0.0/24", None, Some("10.89.0.0/16"));
        assert_eq!(field_of(range), Some("ipRange"));
        let no_subnet = NetworkCreate {
            gateway: Some("10.0.0.1".into()),
            ..base.clone()
        };
        assert_eq!(field_of(no_subnet), Some("gateway"));

        let made = create_network_impl(
            &state,
            &id,
            with(
                "10.89.0.0/24",
                Some("10.89.0.254"),
                Some(" 10.89.0.128/25 "),
            ),
        )
        .await
        .unwrap();
        assert_eq!(made.network.name, "backend");
        assert_eq!(
            made.network.pools[0].gateway.as_deref(),
            Some("10.89.0.254")
        );
        assert_eq!(
            made.network.pools[0].ip_range.as_deref(),
            Some("10.89.0.128/25")
        );
        let err = create_network_impl(&state, &id, base.clone())
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerConflict");

        let join = |container: &str, aliases: &[&str], ip: Option<&str>| NetworkConnect {
            container: container.into(),
            aliases: aliases.iter().map(|a| (*a).to_owned()).collect(),
            ipv4: ip.map(Into::into),
        };
        let err = connect_network_impl(&state, &id, "backend", join("", &[], None))
            .await
            .unwrap_err();
        assert_eq!(err.field, Some("container"));
        let err = connect_network_impl(
            &state,
            &id,
            "backend",
            join("shop-api-api-1", &["a b"], None),
        )
        .await
        .unwrap_err();
        assert_eq!(err.field, Some("aliases"));
        let err = connect_network_impl(
            &state,
            &id,
            "backend",
            join("shop-api-api-1", &[], Some("10.89.0")),
        )
        .await
        .unwrap_err();
        assert_eq!(err.field, Some("ipv4"));
        connect_network_impl(
            &state,
            &id,
            "backend",
            join("shop-api-api-1", &[" api ", ""], None),
        )
        .await
        .unwrap();
        let err = remove_network_impl(&state, &id, "backend")
            .await
            .unwrap_err();
        assert_eq!(
            err.code, "dockerForbidden",
            "a running container is attached"
        );
    }

    #[tokio::test]
    async fn offline_and_unknown_servers_return_coded_errors() {
        let state = demo();
        let err = list_container_groups_impl(&state, &ServerId::new("nem-lab"))
            .await
            .unwrap_err();
        assert_eq!(err.code, "notConnected");
        let err = server_overview_impl(&state, &ServerId::new("nope"))
            .await
            .unwrap_err();
        assert_eq!(err.code, "serverNotFound");
    }

    #[tokio::test]
    async fn demo_servers_without_host_fail_and_are_read_only() {
        let state = demo();
        let lab = ServerId::new("nem-lab");
        let err = state.connect(&lab).await.unwrap_err();
        assert_eq!(err.code, "sshUnreachable");
        assert!(matches!(
            state.connection(&lab).await,
            ConnectionState::Failed { .. }
        ));
        assert_eq!(state.delete(&lab).await.unwrap_err().code, "readOnly");

        let api = ServerId::new("prod-api-01");
        state.disconnect(&api).await;
        assert_eq!(
            list_container_groups_impl(&state, &api)
                .await
                .unwrap_err()
                .code,
            "notConnected"
        );
        state.connect(&api).await.unwrap();
        assert!(list_container_groups_impl(&state, &api).await.is_ok());
    }

    #[tokio::test]
    async fn save_edit_and_delete_a_server() {
        let state = AppState::for_tests(Options::default());

        // New: id from the name, unique.
        let a = state.save(&input("Web 01")).await.unwrap();
        let b = state.save(&input("Web 01")).await.unwrap();
        assert_eq!(a.id.as_str(), "web-01");
        assert_eq!(b.id.as_str(), "web-01-2");
        assert!(state.secret_status(Some(&a.id)).await.unwrap().password);
        assert!(
            state
                .secret_status(Some(&a.id))
                .await
                .unwrap()
                .saved_in_keychain
        );

        let listed = list_servers_impl(&state).await.unwrap();
        assert_eq!(listed.len(), 2);
        assert!(!listed[0].builtin);

        // Edit: switch to agent auth; the password is dropped.
        let mut edit = input("Web 01 renamed");
        edit.id = Some(a.id.clone());
        edit.auth = AuthMethod::Agent { fingerprint: None };
        edit.secret = None;
        edit.trusted_host_key = None;
        let saved = state.save(&edit).await.unwrap();
        assert_eq!(saved.id, a.id, "id stays when renamed");
        assert_eq!(state.profile(&a.id).unwrap().name, "Web 01 renamed");
        edit.auth = AuthMethod::Password;
        edit.secret = None;
        let err = state.save(&edit).await.unwrap_err();
        assert_eq!(err.field, Some("secret"), "old password was deleted");

        state.delete(&a.id).await.unwrap();
        assert_eq!(state.profile(&a.id).unwrap_err().code, "serverNotFound");
    }

    #[tokio::test]
    async fn password_is_required_and_unsaved_secrets_live_for_the_session() {
        let state = AppState::for_tests(Options::default());
        let mut no_pw = input("db");
        no_pw.secret = None;
        let err = state.save(&no_pw).await.unwrap_err();
        assert_eq!((err.code, err.field), ("invalid", Some("secret")));

        let mut session_only = input("db");
        session_only.save_secret = false;
        let p = state.save(&session_only).await.unwrap();
        let st = state.secret_status(Some(&p.id)).await.unwrap();
        assert!(st.password);
        assert!(
            !st.saved_in_keychain,
            "session-only secret must report saved_in_keychain = false"
        );
        assert!(st.keychain_available);

        // Editing without save_secret keeps the password session-only.
        let mut edit = input("db renamed");
        edit.id = Some(p.id.clone());
        edit.secret = None;
        edit.save_secret = false;
        state.save(&edit).await.unwrap();
        let st2 = state.secret_status(Some(&p.id)).await.unwrap();
        assert!(st2.password);
        assert!(!st2.saved_in_keychain);

        // KeyFile passphrase can be explicitly cleared with clear_secret.
        let mut kf = input("keybox");
        kf.auth = AuthMethod::KeyFile {
            path: "~/.ssh/id_ed25519".into(),
        };
        kf.secret = Some(nem_secrets::SecretString::new("pass123".into()));
        kf.save_secret = true;
        let kp = state.save(&kf).await.unwrap();
        assert!(state.secret_status(Some(&kp.id)).await.unwrap().passphrase);

        let mut clear = kf.clone();
        clear.id = Some(kp.id.clone());
        clear.secret = None;
        clear.clear_secret = true;
        state.save(&clear).await.unwrap();
        let kst = state.secret_status(Some(&kp.id)).await.unwrap();
        assert!(!kst.passphrase);
        assert!(!kst.saved_in_keychain);
    }

    #[tokio::test]
    async fn new_server_never_inherits_orphaned_keychain_secret() {
        use nem_secrets::{MemorySecretStore, SecretKey, SecretStore};
        use std::sync::Arc;

        let secrets = Arc::new(MemorySecretStore::persistent_for_tests());
        // Pre-populate an orphaned keychain entry for slug "web-01".
        secrets
            .set(&SecretKey::SshPassword(ServerId::new("web-01")), "old-pw")
            .unwrap();
        let state = AppState::new(
            Box::new(nem_storage::MemoryProfileStore::default()),
            secrets,
            Options::default(),
        );

        let mut fresh = input("Web 01");
        fresh.secret = None;
        let err = state.save(&fresh).await.unwrap_err();
        assert_eq!(
            (err.code, err.field),
            ("invalid", Some("secret")),
            "new server must not silently reuse an orphaned keychain password"
        );
    }

    #[tokio::test]
    async fn failing_keychain_leaves_sqlite_untouched_on_save_and_delete() {
        use nem_secrets::{SecretError, SecretKey, SecretStore, SecretString};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        struct ToggleFailStore {
            fail: AtomicBool,
            inner: nem_secrets::MemorySecretStore,
        }
        impl SecretStore for ToggleFailStore {
            fn get(&self, key: &SecretKey) -> Result<Option<SecretString>, SecretError> {
                if self.fail.load(Ordering::SeqCst) {
                    return Err(SecretError::Unavailable("locked".into()));
                }
                self.inner.get(key)
            }
            fn set(&self, key: &SecretKey, value: &str) -> Result<(), SecretError> {
                if self.fail.load(Ordering::SeqCst) {
                    return Err(SecretError::Unavailable("denied".into()));
                }
                self.inner.set(key, value)
            }
            fn delete(&self, key: &SecretKey) -> Result<(), SecretError> {
                if self.fail.load(Ordering::SeqCst) {
                    return Err(SecretError::Unavailable("locked".into()));
                }
                self.inner.delete(key)
            }
            fn is_persistent(&self) -> bool {
                true
            }
        }

        let store = Arc::new(ToggleFailStore {
            fail: AtomicBool::new(true),
            inner: nem_secrets::MemorySecretStore::persistent_for_tests(),
        });
        let state = AppState::new(
            Box::new(nem_storage::MemoryProfileStore::default()),
            store.clone(),
            Options::default(),
        );

        // Save fails when keychain rejects -> profile must NOT exist in SQLite.
        let err = state.save(&input("locked-host")).await.unwrap_err();
        assert_eq!(err.code, "keychain");
        assert!(state.profiles().unwrap().is_empty());

        // Unlock keychain, save succeeds.
        store.fail.store(false, Ordering::SeqCst);
        let saved = state.save(&input("locked-host")).await.unwrap();
        assert_eq!(state.profiles().unwrap().len(), 1);

        // Lock keychain again, delete fails -> profile stays in SQLite (no orphan).
        store.fail.store(true, Ordering::SeqCst);
        let err = state.delete(&saved.id).await.unwrap_err();
        assert_eq!(err.code, "keychain");
        assert!(state.profile(&saved.id).is_ok());

        // Unlock keychain -> delete succeeds cleanly.
        store.fail.store(false, Ordering::SeqCst);
        state.delete(&saved.id).await.unwrap();
        assert!(state.profiles().unwrap().is_empty());
    }

    #[tokio::test]
    async fn unreachable_saved_server_reports_a_coded_error() {
        let state = AppState::for_tests(Options::default());
        let mut i = input("closed");
        i.port = 1; // nothing listens there
        let p = state.save(&i).await.unwrap();
        let err = state.connect(&p.id).await.unwrap_err();
        assert_eq!(err.code, "sshUnreachable");
    }

    /// Real SSH + Docker round trip. Start the host first:
    /// `./dev/test-server/up.sh && cargo test -p nem-desktop -- --ignored`
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn connects_to_local_test_server() {
        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.expect("connect");
        assert!(matches!(
            state.connection(&id).await,
            ConnectionState::Connected { .. }
        ));

        let groups = list_container_groups_impl(&state, &id).await.unwrap();
        assert!(
            groups
                .iter()
                .any(|g| g.project.as_deref() == Some("shop-api"))
        );
        let overview = server_overview_impl(&state, &id).await.unwrap();
        assert!(
            overview
                .info
                .unwrap()
                .docker_version
                .starts_with(char::is_numeric)
        );
        assert_eq!(overview.host_key_verified, Some(false), "dev host: TOFU");

        // Overview data from the real daemon and host.
        let images = list_images_impl(&state, &id).await.unwrap();
        assert!(!images.is_empty());
        let df = disk_usage_impl(&state, &id).await.unwrap();
        assert!(df.images.size > 0);
        recent_events_impl(&state, &id, false).await.unwrap();
        let first = host_stats_impl(&state, &id).await.unwrap();
        assert!(first.cpu_percent.is_some(), "two samples on the first call");
        assert!(first.mem_used.unwrap() < first.mem_total.unwrap());
        assert!(first.disk.is_some());
        let second = host_stats_impl(&state, &id).await.unwrap();
        assert!(second.cpu_percent.is_some(), "compared with the first call");

        // Reconnecting checks the host key stored on first use.
        state.disconnect(&id).await;
        state
            .connect(&id)
            .await
            .expect("reconnect with known host key");
    }

    /// Container calls over the real HTTP-over-SSH path, against the seeded
    /// docker-in-docker test host. Leaves the containers as it found them.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn container_calls_against_local_test_server() {
        use nem_core::{ContainerState, LogStream};

        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.expect("connect");
        let backend = state.backend(&id).await.unwrap();
        let worker = "shop-api-worker-1";

        let d = backend.inspect_container(worker).await.unwrap();
        assert_eq!(d.name, worker);
        assert_eq!(d.state, ContainerState::Running);
        assert_eq!(d.compose.unwrap().project, "shop-api");
        assert!(d.raw.contains("\"Config\""));

        // Logs: a tail, then only what came after it.
        let first = backend
            .container_logs(
                worker,
                &LogsQuery {
                    tail: Some(5),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(!first.is_empty() && first.len() <= 5, "{first:?}");
        assert!(
            first
                .iter()
                .all(|l| l.ts.is_some() && l.text.contains("tick"))
        );
        let last = first.last().unwrap().ts.clone();
        tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
        let more = backend
            .container_logs(
                worker,
                &LogsQuery {
                    after: last.clone(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(!more.is_empty(), "the worker logs every 2 s");
        assert!(more.iter().all(|l| l.ts > last), "no repeats: {more:?}");

        // stderr of the failed standalone job.
        let failed = backend
            .container_logs("backup-nightly", &LogsQuery::default())
            .await
            .unwrap();
        assert!(
            failed
                .iter()
                .any(|l| l.stream == LogStream::Stderr && l.text == "backup failed")
        );

        // Two one-shot stats samples give a CPU delta.
        let a = backend.container_stats(worker).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let b = backend.container_stats(worker).await.unwrap();
        assert!(b.mem_used > 0 && b.mem_limit > 0);
        assert!(b.system_cpu > a.system_cpu && b.read_ms > a.read_ms);

        // Actions, each checked through inspect, back to running at the end.
        let state_of = || async { backend.inspect_container(worker).await.unwrap().state };
        container_action_impl(&state, &id, worker, ContainerAction::Start)
            .await
            .expect("starting a running container is not an error");
        container_action_impl(&state, &id, worker, ContainerAction::Pause)
            .await
            .unwrap();
        assert_eq!(state_of().await, ContainerState::Paused);
        container_action_impl(&state, &id, worker, ContainerAction::Unpause)
            .await
            .unwrap();
        assert_eq!(state_of().await, ContainerState::Running);
        container_action_impl(&state, &id, worker, ContainerAction::Kill)
            .await
            .unwrap();
        assert_eq!(state_of().await, ContainerState::Exited);
        let err = container_action_impl(&state, &id, worker, ContainerAction::Kill)
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerConflict", "{}", err.message);
        container_action_impl(&state, &id, worker, ContainerAction::Start)
            .await
            .unwrap();
        assert_eq!(state_of().await, ContainerState::Running);

        // Removing a running container without force is refused; nothing goes.
        let err: CommandError = backend
            .remove_container(worker, false, false)
            .await
            .unwrap_err()
            .into();
        assert_eq!(err.code, "dockerConflict", "{}", err.message);
        let err: CommandError = backend
            .remove_container("no-such-container", false, false)
            .await
            .unwrap_err()
            .into();
        assert_eq!(err.code, "dockerNotFound");
    }

    /// `docker run` over HTTP-over-SSH against the test host, with the
    /// failures the dialog has to explain. Cleans up what it makes.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn run_calls_against_local_test_server() {
        use nem_core::{ContainerState, PortPublish, RestartPolicy, RunMount, RunMountKind};

        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.expect("connect");
        let backend = state.backend(&id).await.unwrap();
        for old in ["nem-run-test", "nem-run-clash"] {
            let _ = backend.remove_container(old, true, true).await;
        }
        let _ = backend.remove_volume("nem-run-data").await;
        let _ = backend.remove_network("nem-run-net").await;
        let net = NetworkCreate {
            name: "nem-run-net".into(),
            ..Default::default()
        };
        backend.create_network(&net).await.unwrap();

        let spec = ContainerRun {
            image: "alpine:3".into(),
            name: Some(" nem-run-test ".into()),
            command: vec!["sleep".into(), "300".into()],
            env: vec!["GREETING= hi there".into()],
            ports: vec![PortPublish {
                host_ip: Some("127.0.0.1".into()),
                host_port: Some(18099),
                container_port: 80,
                protocol: "tcp".into(),
            }],
            mounts: vec![RunMount {
                kind: RunMountKind::Volume,
                source: "nem-run-data".into(),
                target: "/data".into(),
                read_only: true,
            }],
            network: Some("nem-run-net".into()),
            restart: RestartPolicy::UnlessStopped,
            memory: Some(64 << 20),
            cpus: Some(0.5),
            user: Some("nobody".into()),
            working_dir: Some("/tmp".into()),
            labels: [("team".to_owned(), "web".to_owned())].into(),
            ..Default::default()
        };
        let made = run_container_impl(&state, &id, spec.clone()).await.unwrap();
        assert_eq!(made.name, "nem-run-test");
        let c = backend.inspect_container(&made.id).await.unwrap();
        assert_eq!(c.state, ContainerState::Running);
        assert!(c.env.iter().any(|e| e == "GREETING= hi there"));
        assert_eq!(c.ports[0].public_port, Some(18099));
        assert_eq!(c.ports[0].ip.as_deref(), Some("127.0.0.1"));
        assert_eq!(c.mounts[0].name.as_deref(), Some("nem-run-data"));
        assert!(c.mounts[0].read_only);
        assert_eq!(c.networks[0].name, "nem-run-net");
        assert_eq!(c.restart_policy, "unless-stopped");
        assert_eq!((c.memory_limit, c.cpu_limit), (Some(64 << 20), Some(0.5)));
        assert_eq!(c.user.as_deref(), Some("nobody"));
        assert_eq!(c.labels["team"], "web");

        let err = run_container_impl(&state, &id, spec.clone())
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerConflict", "{}", err.message);

        // Fails at the start, after the create: nothing may stay behind.
        let clash = ContainerRun {
            name: Some("nem-run-clash".into()),
            ..spec
        };
        let missing_command = ContainerRun {
            ports: Vec::new(),
            command: vec!["no-such-program".into()],
            ..clash.clone()
        };
        for (bad, says) in [(clash, "18099"), (missing_command, "no-such-program")] {
            let err = run_container_impl(&state, &id, bad).await.unwrap_err();
            assert!(err.message.contains(says), "{}", err.message);
            let left = backend.inspect_container("nem-run-clash").await;
            assert!(matches!(left, Err(DockerError::Api { status: 404, .. })));
        }

        // A host path that is not there is an error, not a new directory.
        let bind = ContainerRun {
            image: "alpine:3".into(),
            mounts: vec![RunMount {
                kind: RunMountKind::Bind,
                source: "/srv/no-such-dir".into(),
                target: "/data".into(),
                read_only: false,
            }],
            ..Default::default()
        };
        let err = run_container_impl(&state, &id, bind).await.unwrap_err();
        assert!(err.message.contains("does not exist"), "{}", err.message);

        // No name given, gone as soon as it ends. An image given by id is
        // never pulled, even when asked to.
        let short = ContainerRun {
            image: c.image_id.clone(),
            pull: true,
            command: vec!["true".into()],
            auto_remove: true,
            ..Default::default()
        };
        let made = run_container_impl(&state, &id, short).await.unwrap();
        assert!(made.name.contains('_'), "docker's own name: {}", made.name);

        backend
            .remove_container("nem-run-test", true, false)
            .await
            .unwrap();
        backend.remove_volume("nem-run-data").await.unwrap();
        backend.remove_network("nem-run-net").await.unwrap();
    }

    #[tokio::test]
    async fn event_store_on_a_demo_server() {
        use nem_core::EventStoreState::*;

        let state = AppState::for_tests(Options {
            demo: true,
            dev_test_server: false,
        });
        let id = ServerId::new("prod-api-01");
        state.connect(&id).await.unwrap();
        let stored = || EventsQuery {
            stored: true,
            ..Default::default()
        };

        let status = event_store_status_impl(&state, &id).await.unwrap();
        assert_eq!((status.state, status.has_volume), (Missing, false));
        let err = list_events_impl(&state, &id, stored()).await.unwrap_err();
        assert_eq!(err.code, "noEventStore");
        assert!(
            !recent_events_impl(&state, &id, true)
                .await
                .unwrap()
                .is_empty()
        );

        let status = install_event_store_impl(&state, &id).await.unwrap();
        assert_eq!((status.state, status.has_volume), (Recording, true));
        let page = list_events_impl(&state, &id, stored()).await.unwrap();
        assert!(page.events.iter().any(|e| e.action == "die"));
        assert!(!page.events.iter().any(|e| e.action.starts_with("exec_")));
        let follow = EventsQuery {
            after_nano: page.events[0].time_nano.clone(),
            ..stored()
        };
        let page = list_events_impl(&state, &id, follow).await.unwrap();
        assert!(page.events.is_empty());

        remove_event_store_impl(&state, &id, false).await.unwrap();
        let status = event_store_status_impl(&state, &id).await.unwrap();
        assert_eq!((status.state, status.has_volume), (Missing, true));
        remove_event_store_impl(&state, &id, true).await.unwrap();
        let status = event_store_status_impl(&state, &id).await.unwrap();
        assert!(!status.has_volume);
    }

    /// The event store on a real daemon: keeps what the daemon's memory
    /// loses, resumes after a stop and drops what is over the limit.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh) and internet"]
    async fn event_store_against_local_test_server() {
        use nem_core::EventStoreState::*;
        use nem_docker::{EVENT_STORE_NAME, MAX_STORED_EVENTS};

        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.expect("connect");
        let backend = state.backend(&id).await.unwrap();
        let sh = async |cmd: &str| {
            let crate::state::Backend::Remote(host) = &*backend else {
                panic!("not a real server")
            };
            let out = host.session().exec(cmd).await.unwrap();
            assert!(
                out.success(),
                "{cmd}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            out.stdout_trimmed()
        };
        let list = async |stored: bool| -> Vec<DockerEvent> {
            let query = EventsQuery {
                window_secs: (!stored).then_some(3600),
                stored,
                ..Default::default()
            };
            list_events_impl(&state, &id, query).await.unwrap().events
        };
        let made = |events: &[DockerEvent], name: &str| {
            let hit = |e: &&DockerEvent| e.name == name && e.action == "create";
            events.iter().filter(hit).count()
        };
        // Left by a failed run; creating an existing volume is no event.
        sh("docker volume rm -f nem-ev-a nem-ev-b").await;
        remove_event_store_impl(&state, &id, true).await.unwrap();

        // A socket nobody answers on: says so and leaves no container.
        if let crate::state::Backend::Remote(host) = &*backend {
            let err = host.docker().store_install("/etc/hostname").await;
            let err = err.unwrap_err().to_string();
            assert!(err.contains("curl"), "{err}");
        }
        let status = event_store_status_impl(&state, &id).await.unwrap();
        assert_eq!(status.state, Missing);

        let status = install_event_store_impl(&state, &id).await.unwrap();
        assert_eq!((status.state, status.has_volume), (Recording, true));
        // Installing again changes nothing.
        let before = sh("docker inspect -f '{{.Id}}' nem-events").await;
        install_event_store_impl(&state, &id).await.unwrap();
        assert_eq!(sh("docker inspect -f '{{.Id}}' nem-events").await, before);

        // Push an event out of the daemon's memory with health check noise.
        sh("docker volume create nem-ev-a").await;
        sh("for i in $(seq 200); do docker exec shop-api-cache-1 true; done").await;
        assert_eq!(made(&list(false).await, "nem-ev-a"), 0, "still in RAM");
        let events = list(true).await;
        assert_eq!(made(&events, "nem-ev-a"), 1);
        assert!(!events.iter().any(|e| e.action.starts_with("exec_")));

        // Missed while stopped: taken from the daemon, once.
        backend
            .container_action(EVENT_STORE_NAME, ContainerAction::Stop)
            .await
            .unwrap();
        let status = event_store_status_impl(&state, &id).await.unwrap();
        assert_eq!(status.state, Stopped);
        // The daemon is asked for whole seconds: let this one pass.
        sh("docker volume create nem-ev-b && sleep 1.1").await;
        assert_eq!(made(&list(true).await, "nem-ev-b"), 1);
        install_event_store_impl(&state, &id).await.unwrap();
        let events = list(true).await;
        assert_eq!(made(&events, "nem-ev-a"), 1);
        assert_eq!(made(&events, "nem-ev-b"), 1);

        // Over the limit: the oldest go, in the file as well.
        sh("img=$(docker inspect -f '{{.Image}}' shop-api-cache-1); \
            for i in $(seq 600); do docker tag $img nem-ev:x && docker rmi nem-ev:x; done")
        .await;
        let events = list(true).await;
        assert_eq!(events.len(), MAX_STORED_EVENTS);
        assert_eq!(made(&events, "nem-ev-a"), 0);
        assert!(events.windows(2).all(|w| w[0].time >= w[1].time));
        let lines = sh("docker exec nem-events wc -l /data/events.jsonl").await;
        let lines: usize = lines.split(' ').next().unwrap().parse().unwrap();
        assert!((1000..1100).contains(&lines), "{lines}");

        // The events survive the container.
        remove_event_store_impl(&state, &id, false).await.unwrap();
        let err = list_events_impl(
            &state,
            &id,
            EventsQuery {
                stored: true,
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "noEventStore");
        install_event_store_impl(&state, &id).await.unwrap();
        assert_eq!(list(true).await.len(), MAX_STORED_EVENTS);

        remove_event_store_impl(&state, &id, true).await.unwrap();
        let status = event_store_status_impl(&state, &id).await.unwrap();
        assert_eq!((status.state, status.has_volume), (Missing, false));

        // Something else with that name is left alone.
        sh("docker volume create nem-events").await;
        let err = install_event_store_impl(&state, &id).await.unwrap_err();
        assert_eq!(err.code, "dockerConflict", "{}", err.message);
        sh("docker volume rm nem-events nem-ev-a nem-ev-b").await;
    }

    /// Image calls over HTTP-over-SSH against the test host: inspect,
    /// pull (needs the test host to reach Docker Hub), remove, prune of
    /// dangling images only, so the seeded images stay.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh) and internet"]
    async fn image_calls_against_local_test_server() {
        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.expect("connect");

        let images = list_images_impl(&state, &id).await.unwrap();
        let used = images
            .iter()
            .find(|i| i.containers.unwrap_or(0) > 0)
            .expect("seeded containers use an image");
        let backend = state.backend(&id).await.unwrap();
        let d = backend.inspect_image(&used.id).await.unwrap();
        assert_eq!(d.id, used.id);
        assert!(!d.history.is_empty() && d.layer_count > 0);
        assert!(d.platform.starts_with("linux/"));

        // Running an image the host lacks pulls it first.
        let _ = remove_image_impl(&state, &id, "hello-world:linux", false).await;
        let spec = ContainerRun {
            image: "hello-world:linux".into(),
            auto_remove: true,
            ..Default::default()
        };
        run_container_impl(&state, &id, spec).await.unwrap();
        let _ = remove_image_impl(&state, &id, "hello-world:linux", true).await;

        let pulled = pull_image_impl(&state, &id, "busybox:1.36").await.unwrap();
        assert!(pulled.status.starts_with("Status:"), "{pulled:?}");
        let again = pull_image_impl(&state, &id, "busybox:1.36").await.unwrap();
        assert!(again.up_to_date);
        let err = pull_image_impl(&state, &id, "busybox:does-not-exist-nem")
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerNotFound", "{}", err.message);

        let removed = remove_image_impl(&state, &id, "busybox:1.36", false)
            .await
            .unwrap();
        assert!(removed.untagged.iter().any(|t| t == "busybox:1.36"));
        let err = remove_image_impl(&state, &id, "busybox:1.36", false)
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerNotFound");

        prune_images_impl(&state, &id, false).await.unwrap();
        let after = list_images_impl(&state, &id).await.unwrap();
        assert!(after.iter().any(|i| i.id == used.id));
    }

    /// Volume calls over HTTP-over-SSH against the test host: create with
    /// labels, list, sizes, inspect, refused while in use, remove, and a
    /// prune of unused anonymous volumes only.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn volume_calls_against_local_test_server() {
        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.expect("connect");
        let backend = state.backend(&id).await.unwrap();
        let name = "nem-test-volume";
        let _ = backend.remove_volume(name).await;

        let mut spec = VolumeCreate {
            name: Some(name.into()),
            ..Default::default()
        };
        spec.labels.insert("nem.test".into(), "yes".into());
        let made = create_volume_impl(&state, &id, spec).await.unwrap();
        assert_eq!(made.volume.labels["nem.test"], "yes");
        assert!(made.volume.created > 0);
        assert!(!made.volume.anonymous);

        let vols = list_volumes_impl(&state, &id).await.unwrap();
        assert!(vols.iter().any(|v| v.name == name));
        let usage = backend.volume_usage().await.unwrap();
        let mine = usage.iter().find(|u| u.name == name).unwrap();
        assert_eq!(mine.ref_count, Some(0));
        let d = backend.inspect_volume(name).await.unwrap();
        assert_eq!(d.volume.driver, "local");
        assert!(d.raw.contains(name));

        // The seed: cache mounts the compose volume, web an anonymous one.
        let redis = vols
            .iter()
            .find(|v| v.name == "shop-api_redis-data")
            .unwrap();
        assert_eq!(redis.compose_project.as_deref(), Some("shop-api"));
        let containers = backend.list_containers(true).await.unwrap();
        let web = containers
            .iter()
            .find(|c| c.name == "shop-api-web-1")
            .unwrap();
        let anon = vols.iter().find(|v| v.name == web.volumes[0].name).unwrap();
        assert!(anon.anonymous);
        assert_eq!(web.volumes[0].destination, "/var/cache/nginx");
        let used = usage.iter().find(|u| u.name == redis.name).unwrap();
        assert_eq!(used.ref_count, Some(1));
        // In use: refused.
        let err = remove_volume_impl(&state, &id, &redis.name)
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerConflict", "{}", err.message);

        remove_volume_impl(&state, &id, name).await.unwrap();
        let err = backend.inspect_volume(name).await.unwrap_err();
        assert!(matches!(err, DockerError::Api { status: 404, .. }));
        // Anonymous only: the unused named seed volume stays.
        prune_volumes_impl(&state, &id, false).await.unwrap();
        let after = list_volumes_impl(&state, &id).await.unwrap();
        assert!(after.iter().any(|v| v.name == "old-data"));
        assert!(after.iter().any(|v| v.name == anon.name), "in use");
    }

    /// Networks on the test host: the seed's compose networks, create with
    /// a fixed subnet, connect a stopped and a running container, the
    /// daemon's refusals, then prune.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn network_calls_against_local_test_server() {
        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.expect("connect");
        let backend = state.backend(&id).await.unwrap();
        let name = "nem-test-net";
        for c in ["backup-nightly", "shop-api-worker-1"] {
            let _ = backend.disconnect_network(name, c, true).await;
        }
        let _ = backend.remove_network(name).await;

        let nets = list_networks_impl(&state, &id).await.unwrap();
        let find = |n: &str| nets.iter().find(|x| x.name == n).unwrap().clone();
        assert!(find("bridge").builtin);
        let internal = find("shop-api_backend");
        assert!(internal.internal);
        assert_eq!(internal.compose_project.as_deref(), Some("shop-api"));
        let old = find("old-net");
        assert_eq!(old.pools[0].subnet.as_deref(), Some("10.89.0.0/24"));
        assert!(old.created > 0);

        let containers = backend.list_containers(true).await.unwrap();
        let cache = containers
            .iter()
            .find(|c| c.name == "shop-api-cache-1")
            .unwrap();
        assert_eq!(cache.networks.len(), 2);
        assert!(
            cache
                .networks
                .iter()
                .all(|n| n.ip.is_some() && !n.network_id.is_empty())
        );
        let d = backend.inspect_network(&internal.id).await.unwrap();
        let names: Vec<&str> = d.endpoints.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["shop-api-cache-1", "shop-api-worker-1"]);
        assert!(d.endpoints[0].ipv4.as_deref().unwrap().contains('/'));

        let mut spec = NetworkCreate {
            name: name.into(),
            subnet: Some("10.90.0.0/24".into()),
            gateway: Some("10.90.0.1".into()),
            ..Default::default()
        };
        spec.labels.insert("nem.test".into(), "yes".into());
        let made = create_network_impl(&state, &id, spec.clone())
            .await
            .unwrap();
        assert_eq!(made.network.driver, "bridge");
        assert_eq!(made.network.labels["nem.test"], "yes");
        assert_eq!(made.network.pools[0].gateway.as_deref(), Some("10.90.0.1"));
        assert_eq!(made.ipam_driver, "default");
        let err = create_network_impl(&state, &id, spec).await.unwrap_err();
        assert_eq!(err.code, "dockerConflict", "{}", err.message);

        // A stopped container can join; it gets its address when it starts.
        let join = |container: &str, ip: Option<&str>| NetworkConnect {
            container: container.into(),
            aliases: vec!["nem-alias".into()],
            ipv4: ip.map(Into::into),
        };
        connect_network_impl(
            &state,
            &id,
            name,
            join("backup-nightly", Some("10.90.0.20")),
        )
        .await
        .unwrap();
        connect_network_impl(&state, &id, name, join("shop-api-worker-1", None))
            .await
            .unwrap();
        let containers = backend.list_containers(true).await.unwrap();
        let backup = containers
            .iter()
            .find(|c| c.name == "backup-nightly")
            .unwrap();
        // Joined while stopped: no endpoint yet, so the daemon gives no id.
        let link = backup.networks.iter().find(|n| n.name == name).unwrap();
        assert!(link.network_id.is_empty() || link.network_id == made.network.id);
        let d = backend.inspect_network(name).await.unwrap();
        assert_eq!(
            d.endpoints.len(),
            1,
            "only running containers have endpoints"
        );
        assert!(
            d.endpoints[0]
                .ipv4
                .as_deref()
                .unwrap()
                .starts_with("10.90.0.")
        );

        let err = remove_network_impl(&state, &id, name).await.unwrap_err();
        assert_eq!(err.code, "dockerForbidden", "{}", err.message);
        let err = remove_network_impl(&state, &id, "bridge")
            .await
            .unwrap_err();
        assert_eq!(err.code, "dockerForbidden", "{}", err.message);

        backend
            .disconnect_network(name, "shop-api-worker-1", false)
            .await
            .unwrap();
        backend
            .disconnect_network(name, "backup-nightly", false)
            .await
            .unwrap();
        remove_network_impl(&state, &id, &made.network.id)
            .await
            .unwrap();
        let err = backend.inspect_network(name).await.unwrap_err();
        assert!(matches!(err, DockerError::Api { status: 404, .. }));

        let pruned = backend.prune_networks().await.unwrap();
        assert!(pruned.deleted.contains(&"old-net".to_owned()), "{pruned:?}");
        let after = list_networks_impl(&state, &id).await.unwrap();
        assert!(after.iter().any(|n| n.name == "shop-api_backend"), "in use");
    }

    /// The Add server flow against the test host: probe → save → refused
    /// until the key is trusted → connect; a wrong saved key is refused.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn add_server_flow_against_local_test_server() {
        let state = AppState::for_tests(Options::default());
        let key = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../dev/test-server/keys/id_ed25519");
        let mut i = input("Local test");
        i.auth = AuthMethod::KeyFile {
            path: key.to_string_lossy().into_owned(),
        };
        i.secret = None;
        i.trusted_host_key = None;

        let report = state.probe(&i).await.unwrap();
        assert!(report.ok, "{report:#?}");
        let fp = report.host_key.unwrap().fingerprint;
        assert_eq!(report.host_key_status, Some(nem_remote::HostKeyStatus::New));

        // Saved without a confirmed key: connect refuses before login.
        let p = state.save(&i).await.unwrap();
        let err = state.connect(&p.id).await.unwrap_err();
        assert_eq!(err.code, "hostKeyUnknown");
        assert_eq!(err.host_key.as_deref(), Some(fp.as_str()));

        state.trust_host_key(&p.id, &fp).await.unwrap();
        state.connect(&p.id).await.expect("connect after trusting");

        // A wrong saved key is a hard stop.
        state.trust_host_key(&p.id, "SHA256:wrong").await.unwrap();
        state.disconnect(&p.id).await;
        assert_eq!(
            state.connect(&p.id).await.unwrap_err().code,
            "hostKeyChanged"
        );
    }

    /// Edits and runs the sample stack on the local test host, then puts
    /// its files and containers back as they were.
    #[tokio::test]
    #[ignore = "needs ./dev/test-server/up.sh"]
    async fn compose_calls_against_local_test_server() {
        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.expect("connect");
        let backend = state.backend(&id).await.unwrap();
        let groups = list_container_groups_impl(&state, &id).await.unwrap();
        let project = project_of(&groups, "shop-api");
        assert_eq!(project.working_dir, "/home/deploy/shop-api");
        assert_eq!(project.config_files, ["/home/deploy/shop-api/compose.yml"]);

        let files = backend.compose_files(&project).await.unwrap();
        assert_eq!(files.len(), 2);
        let (compose, env) = (files[0].clone(), files[1].clone());
        assert_eq!(env.kind, nem_core::ComposeFileKind::Env);
        assert!(env.exists && env.content.contains("WEB_PORT=8080"));

        // `docker compose config` on an edit, without touching the file.
        let check = backend
            .compose_check(&project, &compose.path, "services:\n  web:\n\timage: x\n")
            .await
            .unwrap();
        assert!(!check.ok);
        // Compose's message names the real file, not the temporary copy.
        assert!(
            check.output.contains("/home/deploy/shop-api/compose.yml")
                && !check.output.contains(".nem-edit-"),
            "{}",
            check.output
        );
        let check = backend
            .compose_check(&project, &env.path, "WEB_PORT=9000\n")
            .await
            .unwrap();
        assert!(check.ok, "{}", check.output);

        // A rejected save leaves the file as it was.
        let err = save_compose_file_impl(
            &state,
            &id,
            &project,
            &ComposeSave {
                path: compose.path.clone(),
                content: "services: [\n".into(),
                base_version: compose.version.clone(),
            },
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "composeInvalid");
        assert_eq!(backend.compose_files(&project).await.unwrap()[0], compose);

        // New port through .env, then `up -d` applies it.
        let saved = save_compose_file_impl(
            &state,
            &id,
            &project,
            &ComposeSave {
                path: env.path.clone(),
                content: env.content.replace("8080", "8081"),
                base_version: env.version.clone(),
            },
        )
        .await
        .unwrap();
        let backup = saved.backup.clone().expect("backup of the old .env");
        assert!(
            backup.starts_with("/home/deploy/shop-api/.nem-backup/.env."),
            "{backup}"
        );
        let run = backend
            .compose_run(&project, ComposeAction::Up)
            .await
            .unwrap();
        assert!(run.ok, "{}", run.output);
        let web_port = |cs: &[nem_core::ContainerSummary]| {
            cs.iter()
                .find(|c| c.name == "shop-api-web-1")
                .and_then(|c| c.ports.iter().find_map(|p| p.public_port))
        };
        assert_eq!(
            web_port(&backend.list_containers(true).await.unwrap()),
            Some(8081)
        );
        // The .env keeps its private mode after the move.
        let mode = backend_exec(&backend, "stat -c %a /home/deploy/shop-api/.env").await;
        assert_eq!(mode, "600");

        // Down removes the containers; up brings them back.
        let down = backend
            .compose_run(&project, ComposeAction::Down)
            .await
            .unwrap();
        assert!(down.ok, "{}", down.output);
        let left = backend.list_containers(true).await.unwrap();
        assert!(!left.iter().any(|c| c.name.starts_with("shop-api-")));

        // Put things back.
        save_compose_file_impl(
            &state,
            &id,
            &project,
            &ComposeSave {
                path: env.path.clone(),
                content: env.content.clone(),
                base_version: saved.file.version.clone(),
            },
        )
        .await
        .unwrap();
        let up = backend
            .compose_run(&project, ComposeAction::Up)
            .await
            .unwrap();
        assert!(up.ok, "{}", up.output);
        assert_eq!(
            web_port(&backend.list_containers(true).await.unwrap()),
            Some(8080)
        );

        let failed = backend
            .compose_run(
                &ComposeProject {
                    working_dir: "/home/deploy/nowhere".into(),
                    ..project.clone()
                },
                ComposeAction::Pull,
            )
            .await
            .unwrap();
        assert!(!failed.ok);
        assert!(failed.output.contains("nowhere"), "{}", failed.output);
    }

    async fn backend_exec(backend: &crate::state::Backend, cmd: &str) -> String {
        match backend {
            crate::state::Backend::Remote(r) => {
                r.session().exec(cmd).await.unwrap().stdout_trimmed()
            }
            crate::state::Backend::Mock(_) => unreachable!("real host only"),
        }
    }
}

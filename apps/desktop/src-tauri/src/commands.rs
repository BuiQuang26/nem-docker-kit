//! Tauri commands. Names and payloads mirror `src/api/types.ts`.

use nem_core::{
    ConnectionState, ContainerGroup, DiskUsage, DockerEvent, HostStats, ImageSummary, ServerId,
    ServerInfo, ServerProfile, group_by_compose,
};
use nem_remote::ProbeReport;
use nem_ssh::{AgentKey, SshConfigHost};
use serde::Serialize;
use tauri::State;

use crate::error::CommandError;
use crate::form::ServerInput;
use crate::state::{AppState, SecretStatus};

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
) -> Result<Vec<DockerEvent>, CommandError> {
    recent_events_impl(&state, &server_id).await
}

#[tauri::command]
pub async fn host_stats(
    state: State<'_, AppState>,
    server_id: ServerId,
) -> Result<HostStats, CommandError> {
    host_stats_impl(&state, &server_id).await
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
    server_id: ServerId,
) -> Result<SecretStatus, CommandError> {
    state.secret_status(&server_id).await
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
            let info = backend.server_info().await?;
            state.set_container_count(id, info.containers_total).await;
            (Some(info), backend.host_key_verified())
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
    let mut images = state.backend(id).await?.list_images().await?;
    images.sort_by_key(|i| std::cmp::Reverse(i.created));
    Ok(images)
}

async fn disk_usage_impl(state: &AppState, id: &ServerId) -> Result<DiskUsage, CommandError> {
    state.profile(id)?;
    Ok(state.backend(id).await?.disk_usage().await?)
}

async fn recent_events_impl(
    state: &AppState,
    id: &ServerId,
) -> Result<Vec<DockerEvent>, CommandError> {
    state.profile(id)?;
    Ok(state
        .backend(id)
        .await?
        .recent_events(RECENT_EVENTS)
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
            secret: Some("pw".into()),
            save_secret: true,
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
        let events = recent_events_impl(&state, &id).await.unwrap();
        assert!(
            events.windows(2).all(|w| w[0].time >= w[1].time),
            "newest first"
        );
        let host = host_stats_impl(&state, &id).await.unwrap();
        assert_eq!(host.cpu_percent, Some(34.0));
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
        assert!(state.secret_status(&a.id).await.unwrap().password);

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
        assert!(state.secret_status(&p.id).await.unwrap().password);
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
        recent_events_impl(&state, &id).await.unwrap();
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
}

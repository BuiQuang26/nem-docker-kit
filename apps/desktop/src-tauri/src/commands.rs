//! Tauri commands. Names and payloads mirror `src/api/types.ts`.

use nem_core::{
    ConnectionState, ContainerGroup, ServerId, ServerInfo, ServerProfile, group_by_compose,
};
use nem_docker::DockerApi;
use nem_storage::ProfileStore;
use serde::Serialize;
use tauri::State;

use crate::error::CommandError;
use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerListItem {
    pub profile: ServerProfile,
    pub connection: ConnectionState,
    pub container_count: Option<u32>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerOverview {
    pub profile: ServerProfile,
    pub address: String,
    pub connection: ConnectionState,
    pub info: Option<ServerInfo>,
}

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

// The `_impl` functions take plain references so they can be unit-tested
// without a Tauri runtime.

async fn list_servers_impl(state: &AppState) -> Result<Vec<ServerListItem>, CommandError> {
    let mut out = Vec::new();
    for profile in state.profiles.list()? {
        let container_count = match state.hosts.get(&profile.id) {
            Some(host) => Some(host.server_info().await?.containers_total),
            None => None,
        };
        out.push(ServerListItem {
            connection: state.connection(&profile.id),
            profile,
            container_count,
        });
    }
    Ok(out)
}

async fn server_overview_impl(
    state: &AppState,
    id: &ServerId,
) -> Result<ServerOverview, CommandError> {
    let profile = state.profiles.get(id)?;
    let info = match state.hosts.get(id) {
        Some(host) => Some(host.server_info().await?),
        None => None,
    };
    Ok(ServerOverview {
        address: profile.address(),
        connection: state.connection(id),
        profile,
        info,
    })
}

async fn list_container_groups_impl(
    state: &AppState,
    id: &ServerId,
) -> Result<Vec<ContainerGroup>, CommandError> {
    state.profiles.get(id)?;
    let host = state
        .hosts
        .get(id)
        .ok_or_else(|| CommandError::not_connected(id))?;
    Ok(group_by_compose(host.list_containers(true).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sample_state_answers_every_command() {
        let state = AppState::with_sample_data();

        let servers = list_servers_impl(&state).await.unwrap();
        assert_eq!(servers.len(), 5);
        assert_eq!(servers[0].container_count, Some(7));

        let id = ServerId::new("prod-api-01");
        let overview = server_overview_impl(&state, &id).await.unwrap();
        assert_eq!(overview.address, "deploy@10.0.1.12:22");

        let groups = list_container_groups_impl(&state, &id).await.unwrap();
        let names: Vec<_> = groups.iter().map(|g| g.project.as_deref()).collect();
        assert_eq!(names, [Some("monitoring"), Some("shop-api"), None]);
    }

    #[tokio::test]
    async fn offline_and_unknown_servers_return_coded_errors() {
        let state = AppState::with_sample_data();
        let err = list_container_groups_impl(&state, &ServerId::new("nem-lab"))
            .await
            .unwrap_err();
        assert_eq!(err.code, "notConnected");
        let err = server_overview_impl(&state, &ServerId::new("nope"))
            .await
            .unwrap_err();
        assert_eq!(err.code, "serverNotFound");
    }
}

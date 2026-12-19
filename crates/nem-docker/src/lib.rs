//! Docker Engine API for NEM Docker Kit.
//!
//! [`DockerApi`] is what the app talks to. Implementations:
//! - [`mock::MockDocker`]: sample data for the demo servers.
//! - (next) an HTTP/1.1 client over an SSH channel (socket forward or
//!   `docker system dial-stdio`), and a Docker CLI fallback.
//!
//! [`parse`] turns raw Engine API JSON into `nem-core` models, so every
//! transport shares the same parsing.

pub mod container;
pub mod http;
pub mod mock;
pub mod parse;

pub use http::{Connector, HttpDocker};

use std::future::Future;

use nem_core::{
    ContainerAction, ContainerDetail, ContainerStats, ContainerSummary, DiskUsage, DockerEvent,
    ImageSummary, LogLine, LogsQuery, ServerInfo,
};

#[derive(Debug, thiserror::Error)]
pub enum DockerError {
    #[error("transport error: {0}")]
    Transport(String),
    #[error("Docker API returned {status}: {message}")]
    Api { status: u16, message: String },
    #[error("unexpected response from Docker: {0}")]
    Parse(#[from] serde_json::Error),
}

pub trait DockerApi: Send + Sync {
    fn server_info(&self) -> impl Future<Output = Result<ServerInfo, DockerError>> + Send;

    /// `GET /containers/json?all=<all>`.
    fn list_containers(
        &self,
        all: bool,
    ) -> impl Future<Output = Result<Vec<ContainerSummary>, DockerError>> + Send;

    /// `GET /images/json`.
    fn list_images(&self) -> impl Future<Output = Result<Vec<ImageSummary>, DockerError>> + Send;

    /// `GET /system/df`. Slow on hosts with many volumes: the daemon walks
    /// them to measure their size.
    fn disk_usage(&self) -> impl Future<Output = Result<DiskUsage, DockerError>> + Send;

    /// The latest `limit` container and image events, newest first.
    fn recent_events(
        &self,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<DockerEvent>, DockerError>> + Send;

    /// `POST /containers/{id}/<action>`. Starting a running container (or
    /// stopping a stopped one) is not an error.
    fn container_action(
        &self,
        id: &str,
        action: ContainerAction,
    ) -> impl Future<Output = Result<(), DockerError>> + Send;

    /// `DELETE /containers/{id}`; `force` kills it first, `volumes` also
    /// removes its anonymous volumes.
    fn remove_container(
        &self,
        id: &str,
        force: bool,
        volumes: bool,
    ) -> impl Future<Output = Result<(), DockerError>> + Send;

    /// `GET /containers/{id}/json`.
    fn inspect_container(
        &self,
        id: &str,
    ) -> impl Future<Output = Result<ContainerDetail, DockerError>> + Send;

    /// `GET /containers/{id}/logs`, stdout and stderr, with timestamps.
    fn container_logs(
        &self,
        id: &str,
        query: &LogsQuery,
    ) -> impl Future<Output = Result<Vec<LogLine>, DockerError>> + Send;

    /// One `GET /containers/{id}/stats` sample.
    fn container_stats(
        &self,
        id: &str,
    ) -> impl Future<Output = Result<ContainerStats, DockerError>> + Send;
}

/// Most log lines one call returns, whatever the tail asked for.
pub const MAX_LOG_LINES: u32 = 10_000;

/// Seconds the daemon waits for a container to stop before killing it.
pub const STOP_TIMEOUT_SECS: u32 = 10;

/// Refuses ids that would change the API path (`..`, `?`, `/`).
pub fn check_container_ref(id: &str) -> Result<(), DockerError> {
    if nem_core::is_valid_container_ref(id) {
        Ok(())
    } else {
        Err(DockerError::Api {
            status: 400,
            message: format!("invalid container id {id:?}"),
        })
    }
}

/// Event actions worth listing on the Overview screen. `kill`, `stop`,
/// `exec_*`, `attach`, … are left out: they repeat what `die` says or are
/// noise from health checks.
pub const LISTED_EVENTS: &[&str] = &[
    "create",
    "start",
    "restart",
    "die",
    "oom",
    "health_status",
    "pause",
    "unpause",
    "destroy",
    "pull",
    "delete",
];

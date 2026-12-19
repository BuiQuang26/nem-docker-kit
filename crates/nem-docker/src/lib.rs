//! Docker Engine API for NEM Docker Kit.
//!
//! [`DockerApi`] is what the app talks to. Implementations:
//! - [`mock::MockDocker`]: sample data, used until the SSH transport lands.
//! - (next) an HTTP/1.1 client over an SSH channel (socket forward or
//!   `docker system dial-stdio`), and a Docker CLI fallback.
//!
//! [`parse`] turns raw Engine API JSON into `nem-core` models, so every
//! transport shares the same parsing.

pub mod http;
pub mod mock;
pub mod parse;

pub use http::{Connector, HttpDocker};

use std::future::Future;

use nem_core::{ContainerSummary, DiskUsage, DockerEvent, ImageSummary, ServerInfo};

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

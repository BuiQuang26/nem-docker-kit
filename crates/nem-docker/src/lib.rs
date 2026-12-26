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
mod event_store;
pub mod exec;
pub mod files;
pub mod http;
pub mod image;
pub mod mock;
mod mock_files;
pub mod network;
pub mod parse;
pub mod registry;
pub mod run;
mod tar;
pub mod volume;

pub use event_store::{DEFAULT_SOCKET, EVENT_STORE_NAME};
pub use exec::{ExecHandle, ExecStream};
pub use files::Upload;
pub use http::{Connector, HttpDocker};
pub use registry::RegistryAuth;

use std::future::Future;

use tokio::io::AsyncWrite;

use nem_core::{
    ComposeAction, ComposeCheck, ComposeFile, ComposeProject, ComposeRun, ComposeSave,
    ComposeSaved, ContainerAction, ContainerDetail, ContainerRun, ContainerStats, ContainerSummary,
    DirListing, DiskUsage, DockerEvent, EventStoreStatus, EventsPage, EventsQuery, FileContent,
    ImageDetail, ImageSummary, ImagesRemoved, LogLine, LogsQuery, NetworkConnect, NetworkCreate,
    NetworkDetail, NetworkSummary, NetworksRemoved, PullResult, RunResult, ServerInfo,
    VolumeCreate, VolumeDetail, VolumeSummary, VolumeUsage, VolumesRemoved,
};

#[derive(Debug, thiserror::Error)]
pub enum DockerError {
    #[error("transport error: {0}")]
    Transport(String),
    #[error("Docker API returned {status}: {message}")]
    Api { status: u16, message: String },
    #[error("unexpected response from Docker: {0}")]
    Parse(#[from] serde_json::Error),
    /// An upload would replace this file.
    #[error("{0} already exists")]
    FileExists(String),
    /// Uploaded, but the running container does not see it.
    #[error("{0} was sent but the container does not see it (is it on a tmpfs mount?)")]
    NotVisible(String),
    /// The server has no container that saves events.
    #[error("the event store is not installed on this server")]
    NoEventStore,
    /// The registry refused the pull without a (different) login.
    #[error("{0}")]
    RegistryAuth(String),
    /// Reading or writing the file on this computer failed.
    #[error("{0}")]
    Local(String),
}

/// Errors of the Compose calls, which run the `docker compose` CLI and
/// shell commands on the host rather than the Engine API.
#[derive(Debug, thiserror::Error)]
pub enum ComposeError {
    /// The SSH channel failed.
    #[error("transport error: {0}")]
    Transport(String),
    /// Compose rejected the edited file; the text is what it said.
    #[error("Compose rejected the file: {0}")]
    Invalid(String),
    /// The file changed on the server since the UI read it.
    #[error("{0} changed on the server since it was opened")]
    Changed(String),
    /// A path the project does not own, or a bad project name.
    #[error("not a file of this project: {0}")]
    NotEditable(String),
    /// A shell step failed (permission denied, missing directory…).
    #[error("{0}")]
    Failed(String),
}

/// Compose projects on one host: their files and `docker compose` runs.
pub trait ComposeApi: Send + Sync {
    /// The project's Compose files, then its `.env` (which may not exist).
    fn compose_files(
        &self,
        project: &ComposeProject,
    ) -> impl Future<Output = Result<Vec<ComposeFile>, ComposeError>> + Send;

    /// `docker compose config` with `content` in place of the file at `path`.
    fn compose_check(
        &self,
        project: &ComposeProject,
        path: &str,
        content: &str,
    ) -> impl Future<Output = Result<ComposeCheck, ComposeError>> + Send;

    /// Check, back up the current file, then replace it.
    fn compose_save(
        &self,
        project: &ComposeProject,
        save: &ComposeSave,
    ) -> impl Future<Output = Result<ComposeSaved, ComposeError>> + Send;

    /// Run `docker compose <action>` in the project directory.
    fn compose_run(
        &self,
        project: &ComposeProject,
        action: ComposeAction,
    ) -> impl Future<Output = Result<ComposeRun, ComposeError>> + Send;
}

/// Checks done before any Compose call reaches a host.
pub fn check_compose_target(
    project: &ComposeProject,
    path: Option<&str>,
) -> Result<(), ComposeError> {
    project
        .validate()
        .map_err(|field| ComposeError::NotEditable(format!("invalid {field}")))?;
    match path {
        Some(p) if !project.is_editable(p) => Err(ComposeError::NotEditable(p.to_owned())),
        _ => Ok(()),
    }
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

    /// The latest `limit` container and image events, newest first. With
    /// `stored` from the event store, if the server has one.
    fn recent_events(
        &self,
        limit: usize,
        stored: bool,
    ) -> impl Future<Output = Result<Vec<DockerEvent>, DockerError>> + Send;

    /// `GET /events` over a bounded window or incremental cursor, newest first.
    fn list_events(
        &self,
        query: &EventsQuery,
    ) -> impl Future<Output = Result<EventsPage, DockerError>> + Send;

    /// Whether the server saves important events.
    fn event_store_status(
        &self,
    ) -> impl Future<Output = Result<EventStoreStatus, DockerError>> + Send;

    /// Makes the server save important events: pulls a small image, makes a
    /// volume and a container with access to the Docker socket. Starts the
    /// container when it is there but stopped.
    fn install_event_store(
        &self,
    ) -> impl Future<Output = Result<EventStoreStatus, DockerError>> + Send;

    /// Removes that container, and with `delete_events` the volume too.
    fn remove_event_store(
        &self,
        delete_events: bool,
    ) -> impl Future<Output = Result<(), DockerError>> + Send;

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

    /// `docker run -d`: pulls the image when the host lacks it, creates the
    /// container and starts it. A container that cannot start (port taken,
    /// bad command) is removed again, so the same name can be retried.
    fn run_container(
        &self,
        spec: &ContainerRun,
        auth: Option<&RegistryAuth>,
    ) -> impl Future<Output = Result<RunResult, DockerError>> + Send;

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

    /// One directory of a container, running or not.
    fn list_files(
        &self,
        id: &str,
        path: &str,
    ) -> impl Future<Output = Result<DirListing, DockerError>> + Send;

    /// The first [`files::MAX_PREVIEW`] bytes of a file, as text.
    fn read_file(
        &self,
        id: &str,
        path: &str,
    ) -> impl Future<Output = Result<FileContent, DockerError>> + Send;

    /// Writes a file's content to `out`, or with `directory` a tar archive
    /// of that directory.
    fn download_file(
        &self,
        id: &str,
        path: &str,
        directory: bool,
        out: &mut (dyn AsyncWrite + Unpin + Send),
    ) -> impl Future<Output = Result<(), DockerError>> + Send;

    /// Puts one file in the directory `dir`. A new file belongs to root,
    /// as with `docker cp`; a replaced one keeps its owner and mode.
    fn upload_file(
        &self,
        id: &str,
        dir: &str,
        file: Upload<'_>,
    ) -> impl Future<Output = Result<(), DockerError>> + Send;

    /// `GET /images/{name}/json` and `/history`.
    fn inspect_image(
        &self,
        reference: &str,
    ) -> impl Future<Output = Result<ImageDetail, DockerError>> + Send;

    /// `POST /images/create`; waits until the pull ends. `reference`
    /// without a tag pulls `:latest`. `auth` must be for its registry.
    fn pull_image(
        &self,
        reference: &str,
        auth: Option<&RegistryAuth>,
    ) -> impl Future<Output = Result<PullResult, DockerError>> + Send;

    /// `POST /auth`: has the daemon try a registry login. Stores nothing.
    fn check_registry_login(
        &self,
        auth: &RegistryAuth,
    ) -> impl Future<Output = Result<(), DockerError>> + Send;

    /// `DELETE /images/{name}`. A tag only untags when the image has other
    /// tags; `force` also removes an image stopped containers use.
    fn remove_image(
        &self,
        reference: &str,
        force: bool,
    ) -> impl Future<Output = Result<ImagesRemoved, DockerError>> + Send;

    /// `POST /images/prune`: dangling images, or with `all` every image no
    /// container uses.
    fn prune_images(
        &self,
        all: bool,
    ) -> impl Future<Output = Result<ImagesRemoved, DockerError>> + Send;

    /// `GET /volumes`.
    fn list_volumes(&self) -> impl Future<Output = Result<Vec<VolumeSummary>, DockerError>> + Send;

    /// Size and container count of every volume (`GET /system/df`). Slow:
    /// the daemon walks each volume.
    fn volume_usage(&self) -> impl Future<Output = Result<Vec<VolumeUsage>, DockerError>> + Send;

    /// `GET /volumes/{name}`.
    fn inspect_volume(
        &self,
        name: &str,
    ) -> impl Future<Output = Result<VolumeDetail, DockerError>> + Send;

    /// `POST /volumes/create`. A name that exists already returns that
    /// volume, as the daemon does.
    fn create_volume(
        &self,
        spec: &VolumeCreate,
    ) -> impl Future<Output = Result<VolumeDetail, DockerError>> + Send;

    /// `DELETE /volumes/{name}`. Refused (409) while any container, even a
    /// stopped one, uses it.
    fn remove_volume(&self, name: &str) -> impl Future<Output = Result<(), DockerError>> + Send;

    /// `POST /volumes/prune`: unused anonymous volumes, or with `all` every
    /// unused volume.
    fn prune_volumes(
        &self,
        all: bool,
    ) -> impl Future<Output = Result<VolumesRemoved, DockerError>> + Send;

    /// `GET /networks`.
    fn list_networks(
        &self,
    ) -> impl Future<Output = Result<Vec<NetworkSummary>, DockerError>> + Send;

    /// `GET /networks/{id}`; `network` is an id or a name.
    fn inspect_network(
        &self,
        network: &str,
    ) -> impl Future<Output = Result<NetworkDetail, DockerError>> + Send;

    /// `POST /networks/create`, then the new network inspected.
    fn create_network(
        &self,
        spec: &NetworkCreate,
    ) -> impl Future<Output = Result<NetworkDetail, DockerError>> + Send;

    /// `DELETE /networks/{id}`. Refused (403) for `bridge`, `host`, `none`
    /// and while a running container is attached. Stopped containers do not
    /// hold it back: they fail to start afterwards.
    fn remove_network(&self, network: &str)
    -> impl Future<Output = Result<(), DockerError>> + Send;

    /// `POST /networks/{id}/connect`. Works on stopped containers too.
    fn connect_network(
        &self,
        network: &str,
        spec: &NetworkConnect,
    ) -> impl Future<Output = Result<(), DockerError>> + Send;

    /// `POST /networks/{id}/disconnect`.
    fn disconnect_network(
        &self,
        network: &str,
        container: &str,
        force: bool,
    ) -> impl Future<Output = Result<(), DockerError>> + Send;

    /// `POST /networks/prune`: every user-made network no running container
    /// is attached to.
    fn prune_networks(&self) -> impl Future<Output = Result<NetworksRemoved, DockerError>> + Send;
}

/// Most log lines one call returns, whatever the tail asked for.
pub const MAX_LOG_LINES: u32 = 10_000;

/// Seconds the daemon waits for a container to stop before killing it.
pub const STOP_TIMEOUT_SECS: u32 = 10;

/// Longest a pull may take (big images over a slow link).
pub const PULL_TIMEOUT_SECS: u64 = 30 * 60;

/// Longest creating or starting a container may take: the daemon copies the
/// image's files into new volumes first.
pub const RUN_TIMEOUT_SECS: u64 = 2 * 60;

/// Longest a prune may take (the daemon deletes layers one by one).
pub const PRUNE_TIMEOUT_SECS: u64 = 10 * 60;

/// Refuses image references that are not one, or would change the API path.
pub fn check_image_ref(reference: &str) -> Result<(), DockerError> {
    if nem_core::is_valid_image_ref(reference) {
        Ok(())
    } else {
        Err(DockerError::Api {
            status: 400,
            message: format!("invalid image reference {reference:?}"),
        })
    }
}

/// Refuses names that are not a volume name (and could change the API path).
pub fn check_volume_name(name: &str) -> Result<(), DockerError> {
    if nem_core::is_valid_volume_name(name) {
        Ok(())
    } else {
        Err(DockerError::Api {
            status: 400,
            message: format!("invalid volume name {name:?}"),
        })
    }
}

/// Refuses network names or ids that could change the API path.
pub fn check_network_ref(network: &str) -> Result<(), DockerError> {
    if nem_core::is_valid_network_ref(network) {
        Ok(())
    } else {
        Err(DockerError::Api {
            status: 400,
            message: format!("invalid network name {network:?}"),
        })
    }
}

/// Refuses a spec with a value the daemon would misread or reject.
pub fn check_run_spec(spec: &ContainerRun) -> Result<(), DockerError> {
    spec.validate().map_err(|(_, message)| DockerError::Api {
        status: 400,
        message,
    })
}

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

/// Most events one `list_events` call returns, whatever `limit` asked for.
pub const MAX_EVENTS: usize = 500;

/// Longest lookback window allowed for `list_events` (7 days).
pub const MAX_EVENT_WINDOW_SECS: i64 = 7 * 24 * 3600;

/// Default Docker event object types when `EventsQuery::kinds` is empty.
pub const ALL_EVENT_KINDS: &[&str] = &["container", "image", "volume", "network", "daemon"];

/// All Docker event object types accepted in `EventsQuery::kinds`.
pub const ALLOWED_EVENT_KINDS: &[&str] = &[
    "container",
    "image",
    "volume",
    "network",
    "daemon",
    "plugin",
    "service",
    "node",
    "secret",
    "config",
    "builder",
];

/// High-frequency plumbing actions omitted unless `include_noisy` is set.
pub fn is_noisy_event(action: &str) -> bool {
    action.starts_with("exec_")
        || matches!(
            action,
            "attach" | "detach" | "resize" | "top" | "copy" | "archive-path" | "extract-to-dir"
        )
}

/// How many events the event store keeps; older ones are deleted.
pub const MAX_STORED_EVENTS: usize = 1000;

/// Event actions the event store keeps. `kill`, `mount`, `connect` and their
/// opposites are left out: every start or stop of a container repeats them.
pub const IMPORTANT_EVENTS: &[&str] = &[
    "create",
    "start",
    "restart",
    "stop",
    "die",
    "oom",
    "pause",
    "unpause",
    "destroy",
    "rename",
    "update",
    "health_status",
    "pull",
    "push",
    "load",
    "import",
    "tag",
    "untag",
    "delete",
    "remove",
    "prune",
    "reload",
];

/// Whether the Overview lists this event.
pub(crate) fn is_overview_event(e: &DockerEvent) -> bool {
    matches!(e.kind.as_str(), "container" | "image")
        && (LISTED_EVENTS.contains(&e.action.as_str()) || e.action.starts_with("health_status"))
}

/// `query` applied to all stored events (newest first).
pub(crate) fn stored_page(
    mut events: Vec<DockerEvent>,
    now: i64,
    query: &EventsQuery,
) -> EventsPage {
    let since = query
        .since
        .or(query.window_secs.map(|w| now.saturating_sub(w)));
    let nano = |s: &str| s.parse::<i64>().ok();
    let after = query.after_nano.as_deref().and_then(nano);
    events.retain(|e| {
        since.is_none_or(|s| e.time >= s)
            && (query.kinds.is_empty() || query.kinds.contains(&e.kind))
            && after.is_none_or(|a| e.time_nano.as_deref().and_then(nano).is_none_or(|n| n > a))
    });
    let limit = query
        .limit
        .unwrap_or(MAX_STORED_EVENTS)
        .clamp(1, MAX_STORED_EVENTS);
    let truncated = events.len() > limit;
    events.truncate(limit);
    EventsPage {
        events,
        server_time: now,
        truncated,
        hidden_noisy: 0,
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

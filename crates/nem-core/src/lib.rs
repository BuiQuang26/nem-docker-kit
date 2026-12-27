//! Domain models for NEM Docker Kit.
//!
//! This crate has no IO and no async runtime: it only describes servers,
//! connections and Docker objects, so every other crate (and the UI, via
//! serde) speaks the same language.

pub mod compose;
pub mod container;
pub mod detail;
pub mod exec;
pub mod files;
pub mod forward;
pub mod host;
pub mod image;
pub mod network;
pub mod registry;
pub mod run;
pub mod server;
pub mod volume;

pub use compose::{
    BACKUP_DIR, ComposeAction, ComposeCheck, ComposeFile, ComposeFileKind, ComposeProject,
    ComposeRun, ComposeSave, ComposeSaved, ContainerGroup, DEFAULT_COMPOSE_FILES, content_version,
    file_name, group_by_compose, is_clean_absolute_path, is_valid_project_name, join_path,
    tail_output,
};
pub use container::{
    ComposeRef, ContainerNetwork, ContainerState, ContainerSummary, PortMapping, StatsSnapshot,
    VolumeMount,
};
pub use detail::{
    ContainerAction, ContainerDetail, ContainerStats, LogLine, LogStream, LogsQuery, MountInfo,
    NetworkAttachment, is_valid_container_ref,
};
pub use exec::ExecTarget;
pub use files::{DirListing, FileContent, FileEntry, FileKind, is_valid_file_name, sort_entries};
pub use forward::{ForwardTarget, PortForward};
pub use host::{
    DiskPart, DiskUsage, DockerEvent, EventStoreState, EventStoreStatus, EventsPage, EventsQuery,
    FsUsage, HostStats, ImageSummary,
};
pub use image::{
    ImageDetail, ImageLayer, ImagesRemoved, PullResult, is_valid_image_ref, with_default_tag,
};
pub use network::{
    IpamPool, NetworkConnect, NetworkCreate, NetworkDetail, NetworkEndpoint, NetworkFields,
    NetworkSummary, NetworksRemoved, is_predefined_network, is_valid_alias, is_valid_network_ref,
    parse_cidr,
};
pub use registry::{DOCKER_HUB, RegistryLogin, normalize_registry, registry_of};
pub use run::{
    ContainerRun, PortPublish, RestartPolicy, RunMount, RunMountKind, RunResult,
    is_valid_container_name,
};
pub use server::{
    ActiveTransport, AuthMethod, ConnectionState, ServerId, ServerInfo, ServerProfile,
    TransportPreference,
};
pub use volume::{
    VolumeCreate, VolumeDetail, VolumeSummary, VolumeUsage, VolumesRemoved, is_anonymous_name,
    is_valid_volume_name,
};

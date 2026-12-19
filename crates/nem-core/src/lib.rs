//! Domain models for NEM Docker Kit.
//!
//! This crate has no IO and no async runtime: it only describes servers,
//! connections and Docker objects, so every other crate (and the UI, via
//! serde) speaks the same language.

pub mod compose;
pub mod container;
pub mod detail;
pub mod host;
pub mod server;

pub use compose::{ContainerGroup, group_by_compose};
pub use container::{ComposeRef, ContainerState, ContainerSummary, PortMapping, StatsSnapshot};
pub use detail::{
    ContainerAction, ContainerDetail, ContainerStats, LogLine, LogStream, LogsQuery, MountInfo,
    NetworkAttachment, is_valid_container_ref,
};
pub use host::{DiskPart, DiskUsage, DockerEvent, FsUsage, HostStats, ImageSummary};
pub use server::{
    ActiveTransport, AuthMethod, ConnectionState, ServerId, ServerInfo, ServerProfile,
    TransportPreference,
};

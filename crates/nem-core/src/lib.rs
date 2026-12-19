//! Domain models for NEM Docker Kit.
//!
//! This crate has no IO and no async runtime: it only describes servers,
//! connections and Docker objects, so every other crate (and the UI, via
//! serde) speaks the same language.

pub mod compose;
pub mod container;
pub mod server;

pub use compose::{ContainerGroup, group_by_compose};
pub use container::{ComposeRef, ContainerState, ContainerSummary, PortMapping, StatsSnapshot};
pub use server::{
    ActiveTransport, AuthMethod, ConnectionState, ServerId, ServerInfo, ServerProfile,
    TransportPreference,
};

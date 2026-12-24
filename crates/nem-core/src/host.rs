//! Host-level data shown on the Overview screen: images, disk usage,
//! recent events and the host's CPU / memory.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// One item of `GET /images/json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageSummary {
    pub id: String,
    /// `repo:tag` names; empty for a dangling image.
    pub tags: Vec<String>,
    pub size: u64,
    /// Unix timestamp (seconds).
    pub created: i64,
    /// Containers using the image; `None` when the daemon did not count them.
    pub containers: Option<u32>,
}

impl ImageSummary {
    /// Untagged image left behind by a rebuild or a pull (`<none>:<none>`).
    pub fn is_dangling(&self) -> bool {
        self.tags.iter().all(|t| t == "<none>:<none>")
    }
}

/// Size of one kind of object in `GET /system/df`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskPart {
    pub count: u32,
    /// Bytes on disk.
    pub size: u64,
    /// Bytes `docker … prune` could free.
    pub reclaimable: u64,
}

/// What `docker system df` shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskUsage {
    pub images: DiskPart,
    pub containers: DiskPart,
    pub volumes: DiskPart,
    pub build_cache: DiskPart,
}

impl DiskUsage {
    pub fn total(&self) -> u64 {
        self.images.size + self.containers.size + self.volumes.size + self.build_cache.size
    }

    pub fn reclaimable(&self) -> u64 {
        self.images.reclaimable
            + self.containers.reclaimable
            + self.volumes.reclaimable
            + self.build_cache.reclaimable
    }
}

/// One entry of `GET /events`, reduced to what the UI lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DockerEvent {
    /// Unix timestamp (seconds).
    pub time: i64,
    /// Unix timestamp (nanoseconds) as a decimal string so JS never loses 64-bit precision.
    #[serde(default)]
    pub time_nano: Option<String>,
    /// `container`, `image`, `volume`, `network`, `daemon`, …
    pub kind: String,
    /// `start`, `die`, `pull`, … (`health_status: unhealthy` keeps its suffix).
    pub action: String,
    /// Docker actor ID (container id, image ref/id, volume name, network id).
    #[serde(default)]
    pub actor_id: String,
    /// Container name, image reference, volume name, or network name.
    pub name: String,
    /// Exit code of a `die` event.
    pub exit_code: Option<i32>,
    /// Extra actor attributes from the daemon (`image`, `signal`, compose labels, …).
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
}

/// Parameters for `GET /events` on the Events screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventsQuery {
    /// Seconds back from the daemon's clock to read (e.g. 900, 3600, 21600, 86400).
    /// Ignored when `since` is set.
    #[serde(default)]
    pub window_secs: Option<i64>,
    /// Fetch events from this daemon Unix timestamp (seconds) onward (live follow).
    #[serde(default)]
    pub since: Option<i64>,
    /// Drop events with `time_nano <= after_nano` (decimal nanosecond string, exact dedup when following).
    #[serde(default)]
    pub after_nano: Option<String>,
    /// Filter by Docker object types (`container`, `image`, `volume`, `network`, `daemon`).
    /// Empty selects all standard object types.
    #[serde(default)]
    pub kinds: Vec<String>,
    /// Include noisy plumbing actions (`exec_*`, `attach`, `detach`, `resize`, `top`).
    #[serde(default)]
    pub include_noisy: bool,
    /// Read the events the event store saved on the server instead of the
    /// daemon's own memory. Without `window_secs`: all of them.
    #[serde(default)]
    pub stored: bool,
    /// Maximum number of newest events to return.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// One page of Docker events, newest first, paired with the daemon's clock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventsPage {
    pub events: Vec<DockerEvent>,
    /// Daemon Unix timestamp (seconds) used as `until`; pass back as `since` when following.
    pub server_time: i64,
    /// True when more events matched than `limit` allowed.
    pub truncated: bool,
    /// Number of noisy events (`exec_*`, `attach`, …) filtered out when `include_noisy` was false.
    #[serde(default)]
    pub hidden_noisy: usize,
}

/// What the container that saves important events is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EventStoreState {
    /// Not installed on this server.
    Missing,
    Recording,
    /// There, but stopped or paused.
    Stopped,
    /// Keeps restarting.
    Failing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventStoreStatus {
    pub state: EventStoreState,
    /// Its volume exists, maybe with events of an earlier container.
    pub has_volume: bool,
    /// Why it is failing.
    pub error: Option<String>,
}

/// CPU and memory of the Docker host, read from `/proc` over SSH.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStats {
    /// Busy share of all CPUs since the previous sample, 0–100.
    pub cpu_percent: Option<f64>,
    pub mem_total: Option<u64>,
    /// `MemTotal - MemAvailable`, like `free`'s "used".
    pub mem_used: Option<u64>,
    /// The filesystem holding Docker's data directory.
    pub disk: Option<FsUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FsUsage {
    /// Directory asked about (Docker's root dir, e.g. `/var/lib/docker`).
    pub path: String,
    pub mount: String,
    pub total: u64,
    pub used: u64,
}

//! Host-level data shown on the Overview screen: images, disk usage,
//! recent events and the host's CPU / memory.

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
    /// `container`, `image`, `volume`, `network`, …
    pub kind: String,
    /// `start`, `die`, `pull`, … (`health_status: unhealthy` keeps its suffix).
    pub action: String,
    /// Container name or image reference.
    pub name: String,
    /// Exit code of a `die` event.
    pub exit_code: Option<i32>,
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

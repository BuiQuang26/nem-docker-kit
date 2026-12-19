//! One container in depth: inspect data, logs, live stats, and the actions
//! the Containers screen can run on it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{ComposeRef, ContainerState, PortMapping};

/// Lifecycle action on one container (`POST /containers/{id}/<action>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ContainerAction {
    Start,
    Stop,
    Restart,
    Kill,
    Pause,
    Unpause,
}

impl ContainerAction {
    /// Last segment of the Engine API path.
    pub fn api_name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Kill => "kill",
            Self::Pause => "pause",
            Self::Unpause => "unpause",
        }
    }

    /// State the container is in once the action succeeded.
    pub fn resulting_state(self) -> ContainerState {
        match self {
            Self::Start | Self::Restart | Self::Unpause => ContainerState::Running,
            Self::Stop | Self::Kill => ContainerState::Exited,
            Self::Pause => ContainerState::Paused,
        }
    }
}

/// Container ids and names are `[A-Za-z0-9_.-]`; anything else would end
/// up inside an API path, so it is refused.
pub fn is_valid_container_ref(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MountInfo {
    /// `bind`, `volume`, `tmpfs`, …
    pub kind: String,
    /// Volume name (`kind == "volume"`).
    pub name: Option<String>,
    pub source: String,
    pub destination: String,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkAttachment {
    pub name: String,
    pub ip: Option<String>,
    pub gateway: Option<String>,
    pub mac: Option<String>,
    pub aliases: Vec<String>,
}

/// What `GET /containers/{id}/json` says, trimmed to what the UI shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerDetail {
    pub id: String,
    pub name: String,
    /// Image as the container was created from (`Config.Image`).
    pub image: String,
    pub image_id: String,
    pub state: ContainerState,
    /// Unix seconds; `None` when never started.
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    /// Last exit code, when the container is not running.
    pub exit_code: Option<i32>,
    pub oom_killed: bool,
    /// `State.Error`, e.g. why a start failed.
    pub error: Option<String>,
    /// `healthy`, `unhealthy`, `starting`; `None` without a health check.
    pub health: Option<String>,
    pub restart_count: u32,
    /// `no`, `always`, `unless-stopped`, `on-failure`.
    pub restart_policy: String,
    pub created: i64,
    pub command: String,
    pub working_dir: Option<String>,
    pub user: Option<String>,
    pub hostname: Option<String>,
    pub tty: bool,
    /// `KEY=value` entries. May hold secrets: the UI masks the values.
    pub env: Vec<String>,
    pub labels: BTreeMap<String, String>,
    pub ports: Vec<PortMapping>,
    pub mounts: Vec<MountInfo>,
    pub networks: Vec<NetworkAttachment>,
    pub compose: Option<ComposeRef>,
    /// `HostConfig.Memory` in bytes; `None` when unlimited.
    pub memory_limit: Option<u64>,
    /// `HostConfig.NanoCpus` as CPUs; `None` when unlimited.
    pub cpu_limit: Option<f64>,
    /// The whole inspect document, pretty-printed, for the Inspect tab.
    pub raw: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LogStream {
    Stdout,
    Stderr,
}

/// One line of `GET /containers/{id}/logs?timestamps=true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub stream: LogStream,
    /// Daemon timestamp, RFC 3339 with fixed nanoseconds (UTC), so two of
    /// them compare as strings.
    pub ts: Option<String>,
    /// The line, with terminal colour codes removed.
    pub text: String,
}

/// Which log lines to fetch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogsQuery {
    /// Last N lines; `None` for all of them (capped by the caller).
    pub tail: Option<u32>,
    /// Only lines after this timestamp (a [`LogLine::ts`]), for following.
    pub after: Option<String>,
    /// Unix seconds: only lines since then.
    pub since: Option<i64>,
}

/// One sample of `GET /containers/{id}/stats`. Counters are cumulative: the
/// UI turns two samples into rates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerStats {
    /// Unix milliseconds of the sample (daemon clock).
    pub read_ms: i64,
    /// CPU % (100 = one core) when the daemon sent a previous sample too.
    pub cpu_percent: Option<f64>,
    /// Nanoseconds of CPU used by the container.
    pub cpu_total: u64,
    /// Nanoseconds of CPU used by the whole host.
    pub system_cpu: u64,
    pub online_cpus: u32,
    /// Memory in use, page cache left out (what `docker stats` shows).
    pub mem_used: u64,
    pub mem_limit: u64,
    pub net_rx: u64,
    pub net_tx: u64,
    pub blk_read: u64,
    pub blk_write: u64,
    pub pids: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_refs_cannot_escape_the_path() {
        assert!(is_valid_container_ref("shop-api-api-1"));
        assert!(is_valid_container_ref("a1f3c9e2b7d4"));
        assert!(!is_valid_container_ref(""));
        assert!(!is_valid_container_ref("../images/json"));
        assert!(!is_valid_container_ref("x?force=true"));
        assert!(!is_valid_container_ref("a b"));
    }
}

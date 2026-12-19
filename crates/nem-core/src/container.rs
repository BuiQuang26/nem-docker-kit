use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Docker's container `State`, as returned by `GET /containers/json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ContainerState {
    Created,
    Running,
    Paused,
    Restarting,
    Removing,
    Exited,
    Dead,
    Unknown,
}

impl ContainerState {
    pub fn from_docker(state: &str) -> Self {
        match state {
            "created" => Self::Created,
            "running" => Self::Running,
            "paused" => Self::Paused,
            "restarting" => Self::Restarting,
            "removing" => Self::Removing,
            "exited" => Self::Exited,
            "dead" => Self::Dead,
            _ => Self::Unknown,
        }
    }

    pub fn is_running(self) -> bool {
        matches!(self, Self::Running)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortMapping {
    pub ip: Option<String>,
    pub private_port: u16,
    pub public_port: Option<u16>,
    pub protocol: String,
}

/// Compose project/service a container belongs to, read from its labels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeRef {
    pub project: String,
    pub service: Option<String>,
    pub working_dir: Option<String>,
    /// Compose files the project was started from (absolute paths).
    #[serde(default)]
    pub config_files: Vec<String>,
}

impl ComposeRef {
    pub const PROJECT_LABEL: &'static str = "com.docker.compose.project";
    pub const SERVICE_LABEL: &'static str = "com.docker.compose.service";
    pub const WORKING_DIR_LABEL: &'static str = "com.docker.compose.project.working_dir";
    pub const CONFIG_FILES_LABEL: &'static str = "com.docker.compose.project.config_files";

    pub fn from_labels(labels: &BTreeMap<String, String>) -> Option<Self> {
        let project = labels.get(Self::PROJECT_LABEL)?.clone();
        Some(Self {
            project,
            service: labels.get(Self::SERVICE_LABEL).cloned(),
            working_dir: labels.get(Self::WORKING_DIR_LABEL).cloned(),
            // Comma-separated; Compose writes the absolute paths.
            config_files: labels
                .get(Self::CONFIG_FILES_LABEL)
                .map(|v| {
                    v.split(',')
                        .map(str::trim)
                        .filter(|f| !f.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
        })
    }
}

/// Latest resource usage of one container, filled by the stats poller.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsSnapshot {
    pub cpu_percent: f64,
    pub mem_used_bytes: u64,
    pub mem_limit_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerSummary {
    pub id: String,
    pub name: String,
    pub image: String,
    /// Id (`sha256:…`) of the image the container runs.
    #[serde(default)]
    pub image_id: String,
    pub state: ContainerState,
    /// Docker's human status text, e.g. "Up 3 days" (English, from the daemon).
    pub status: String,
    /// Exit code parsed from the status text of an exited container.
    pub exit_code: Option<i32>,
    /// Unix timestamp (seconds) of creation.
    pub created: i64,
    pub ports: Vec<PortMapping>,
    pub compose: Option<ComposeRef>,
    pub stats: Option<StatsSnapshot>,
    /// Named and anonymous volumes it mounts (bind mounts left out).
    #[serde(default)]
    pub volumes: Vec<VolumeMount>,
    /// Networks it is attached to, running or not.
    #[serde(default)]
    pub networks: Vec<ContainerNetwork>,
}

/// A network a container is attached to, from `GET /containers/json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerNetwork {
    pub name: String,
    /// Empty when the daemon does not say: a stopped container that joined
    /// the network after it stopped has no endpoint yet. Match by name then.
    pub network_id: String,
    /// IPv4 address; `None` while the container is not running.
    pub ip: Option<String>,
}

/// A volume mounted into a container, from `GET /containers/json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeMount {
    pub name: String,
    /// Path inside the container.
    pub destination: String,
    pub read_only: bool,
}

impl ContainerSummary {
    /// Short id as shown in the UI (12 hex chars, like the Docker CLI).
    pub fn short_id(&self) -> &str {
        &self.id[..self.id.len().min(12)]
    }
}

/// Parse the exit code out of a status such as `Exited (137) 2 hours ago`.
pub fn exit_code_from_status(status: &str) -> Option<i32> {
    let rest = status.strip_prefix("Exited (")?;
    let end = rest.find(')')?;
    rest[..end].parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_exit_code() {
        assert_eq!(exit_code_from_status("Exited (1) 6 hours ago"), Some(1));
        assert_eq!(
            exit_code_from_status("Exited (137) About a minute ago"),
            Some(137)
        );
        assert_eq!(exit_code_from_status("Up 3 days"), None);
        assert_eq!(exit_code_from_status("Exited (x)"), None);
    }

    #[test]
    fn compose_ref_needs_project_label() {
        let mut labels = BTreeMap::new();
        assert_eq!(ComposeRef::from_labels(&labels), None);
        labels.insert(ComposeRef::PROJECT_LABEL.into(), "shop-api".into());
        labels.insert(ComposeRef::SERVICE_LABEL.into(), "api".into());
        let c = ComposeRef::from_labels(&labels).unwrap();
        assert_eq!(c.project, "shop-api");
        assert_eq!(c.service.as_deref(), Some("api"));
        assert_eq!(c.working_dir, None);
        assert!(c.config_files.is_empty());
        labels.insert(
            ComposeRef::CONFIG_FILES_LABEL.into(),
            "/srv/a/compose.yml, /srv/a/compose.prod.yml".into(),
        );
        let c = ComposeRef::from_labels(&labels).unwrap();
        assert_eq!(
            c.config_files,
            ["/srv/a/compose.yml", "/srv/a/compose.prod.yml"]
        );
    }

    #[test]
    fn unknown_state_does_not_fail() {
        assert_eq!(
            ContainerState::from_docker("running"),
            ContainerState::Running
        );
        assert_eq!(
            ContainerState::from_docker("weird"),
            ContainerState::Unknown
        );
    }
}

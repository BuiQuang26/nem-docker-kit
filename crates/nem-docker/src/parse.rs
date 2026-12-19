//! Engine API JSON → `nem-core` models.

use std::collections::BTreeMap;

use nem_core::{ComposeRef, ContainerState, ContainerSummary, PortMapping};
use serde::Deserialize;

use crate::DockerError;

/// One item of `GET /containers/json`. Only the fields we use; unknown ones
/// are ignored so newer daemons keep working.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawContainer {
    id: String,
    #[serde(default)]
    names: Vec<String>,
    image: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    created: i64,
    #[serde(default)]
    ports: Vec<RawPort>,
    #[serde(default)]
    labels: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Deserialize)]
struct RawPort {
    #[serde(rename = "IP")]
    ip: Option<String>,
    #[serde(rename = "PrivatePort")]
    private_port: u16,
    #[serde(rename = "PublicPort")]
    public_port: Option<u16>,
    #[serde(rename = "Type", default)]
    protocol: String,
}

/// The fields of `GET /version` we use.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct VersionInfo {
    pub version: String,
    pub api_version: String,
}

pub fn version_from_json(body: &[u8]) -> Result<VersionInfo, DockerError> {
    Ok(serde_json::from_slice(body)?)
}

/// The fields of `GET /info` we use.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct HostInfo {
    #[serde(default)]
    pub containers: u32,
    #[serde(default)]
    pub containers_running: u32,
    #[serde(default)]
    pub images: u32,
    #[serde(default)]
    pub operating_system: String,
}

pub fn info_from_json(body: &[u8]) -> Result<HostInfo, DockerError> {
    Ok(serde_json::from_slice(body)?)
}

pub fn containers_from_json(body: &[u8]) -> Result<Vec<ContainerSummary>, DockerError> {
    let raw: Vec<RawContainer> = serde_json::from_slice(body)?;
    Ok(raw.into_iter().map(into_summary).collect())
}

fn into_summary(raw: RawContainer) -> ContainerSummary {
    let labels = raw.labels.unwrap_or_default();
    let name = raw
        .names
        .first()
        .map(|n| n.trim_start_matches('/').to_owned())
        .unwrap_or_else(|| raw.id.chars().take(12).collect());

    let mut ports: Vec<PortMapping> = raw
        .ports
        .into_iter()
        .map(|p| PortMapping {
            ip: p.ip,
            private_port: p.private_port,
            public_port: p.public_port,
            protocol: p.protocol,
        })
        .collect();
    // Docker lists IPv4 and IPv6 bindings separately; keep one of each mapping.
    ports.sort_by_key(|p| (p.private_port, p.public_port, p.protocol.clone()));
    ports.dedup_by(|a, b| {
        a.private_port == b.private_port
            && a.public_port == b.public_port
            && a.protocol == b.protocol
    });

    ContainerSummary {
        exit_code: nem_core::container::exit_code_from_status(&raw.status),
        compose: ComposeRef::from_labels(&labels),
        id: raw.id,
        name,
        image: raw.image,
        state: ContainerState::from_docker(&raw.state),
        status: raw.status,
        created: raw.created,
        ports,
        stats: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"[
      {
        "Id": "a1f3c9e2b7d4e5f60718293a4b5c6d7e8f9012345678901234567890abcdef12",
        "Names": ["/shop-api-api-1"],
        "Image": "ghcr.io/nem/shop-api:1.8.2",
        "Created": 1734300000,
        "State": "running",
        "Status": "Up 3 days",
        "Ports": [
          {"IP": "0.0.0.0", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp"},
          {"IP": "::", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp"}
        ],
        "Labels": {
          "com.docker.compose.project": "shop-api",
          "com.docker.compose.service": "api",
          "com.docker.compose.project.working_dir": "/srv/shop-api"
        },
        "SomeFieldFromTheFuture": true
      },
      {
        "Id": "b2",
        "Names": ["/backup-nightly"],
        "Image": "restic/restic:0.17",
        "State": "exited",
        "Status": "Exited (1) 6 hours ago",
        "Ports": [],
        "Labels": null
      }
    ]"#;

    #[test]
    fn parses_engine_api_list() {
        let list = containers_from_json(SAMPLE.as_bytes()).unwrap();
        assert_eq!(list.len(), 2);

        let api = &list[0];
        assert_eq!(api.name, "shop-api-api-1");
        assert_eq!(api.short_id(), "a1f3c9e2b7d4");
        assert_eq!(api.state, ContainerState::Running);
        assert_eq!(api.ports.len(), 1, "IPv4/IPv6 duplicates are merged");
        assert_eq!(api.compose.as_ref().unwrap().project, "shop-api");

        let backup = &list[1];
        assert_eq!(backup.state, ContainerState::Exited);
        assert_eq!(backup.exit_code, Some(1));
        assert!(backup.compose.is_none());
    }

    #[test]
    fn rejects_non_list() {
        assert!(containers_from_json(br#"{"message":"nope"}"#).is_err());
    }
}

//! Volumes: the list, one volume in depth, and the Volumes screen's actions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ComposeRef;

/// Label Docker (API 1.42+) puts on volumes it creates for a container's
/// `VOLUME` / `-v /path` without a name.
pub const ANONYMOUS_LABEL: &str = "com.docker.volume.anonymous";

/// One item of `GET /volumes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeSummary {
    pub name: String,
    /// `local`, or a plugin (`rexray/ebs`, …).
    pub driver: String,
    /// Where the data lives on the host (`/var/lib/docker/volumes/<name>/_data`).
    pub mountpoint: String,
    /// Unix timestamp (seconds); 0 when the daemon does not say.
    pub created: i64,
    /// `local` or `global`.
    pub scope: String,
    pub labels: BTreeMap<String, String>,
    /// Compose project that created it (`com.docker.compose.project`).
    pub compose_project: Option<String>,
    /// Created for a container without a name (64 hex chars).
    pub anonymous: bool,
}

impl VolumeSummary {
    /// Fills the derived fields from name and labels.
    pub fn new(
        name: String,
        driver: String,
        mountpoint: String,
        created: i64,
        scope: String,
        labels: BTreeMap<String, String>,
    ) -> Self {
        Self {
            compose_project: labels.get(ComposeRef::PROJECT_LABEL).cloned(),
            anonymous: labels.contains_key(ANONYMOUS_LABEL) || is_anonymous_name(&name),
            name,
            driver,
            mountpoint,
            created,
            scope,
            labels,
        }
    }
}

/// Space one volume takes (`GET /system/df`). Slow to measure, so it is
/// fetched apart from the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeUsage {
    pub name: String,
    /// Bytes; `None` when the driver cannot tell (remote drivers).
    pub size: Option<u64>,
    /// Containers that mount it, running or not.
    pub ref_count: Option<u32>,
}

/// What `GET /volumes/{name}` says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeDetail {
    #[serde(flatten)]
    pub volume: VolumeSummary,
    /// Driver options (`type=nfs`, `o=addr=…`, `device=…`).
    pub options: BTreeMap<String, String>,
    /// The inspect JSON, pretty-printed.
    pub raw: String,
}

/// `POST /volumes/create`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeCreate {
    /// `None`: the daemon picks a random (anonymous-looking) name.
    pub name: Option<String>,
    /// `None`: `local`.
    pub driver: Option<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub driver_opts: BTreeMap<String, String>,
}

/// Outcome of pruning volumes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumesRemoved {
    pub deleted: Vec<String>,
    pub space_reclaimed: u64,
}

/// Docker's rule for volume names, `[a-zA-Z0-9][a-zA-Z0-9_.-]+`. Names end
/// up in API paths, so anything else is refused before a request is made.
pub fn is_valid_volume_name(s: &str) -> bool {
    s.len() >= 2
        && s.len() <= 255
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// 64 lowercase hex chars: what the daemon names volumes it creates
/// without a name (older daemons do not label them).
pub fn is_anonymous_name(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_names() {
        for ok in [
            "pgdata",
            "shop-api_redis-data",
            "a.b",
            "0x",
            &"f".repeat(64),
        ] {
            assert!(is_valid_volume_name(ok), "{ok}");
        }
        for bad in ["", "a", "-x", "_x", ".x", "a/b", "../x", "a b", "a?b", "ä1"] {
            assert!(!is_valid_volume_name(bad), "{bad}");
        }
    }

    #[test]
    fn derived_fields() {
        let mut labels = BTreeMap::new();
        labels.insert(ComposeRef::PROJECT_LABEL.into(), "shop-api".into());
        let v = VolumeSummary::new(
            "shop-api_data".into(),
            "local".into(),
            String::new(),
            0,
            "local".into(),
            labels,
        );
        assert_eq!(v.compose_project.as_deref(), Some("shop-api"));
        assert!(!v.anonymous);

        let hex = "3f".repeat(32);
        let v = VolumeSummary::new(
            hex,
            "local".into(),
            String::new(),
            0,
            "local".into(),
            BTreeMap::new(),
        );
        assert!(v.anonymous);
        assert!(!is_anonymous_name(&"3F".repeat(32)));
    }
}

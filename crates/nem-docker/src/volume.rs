//! Parsing for volumes: list, inspect, sizes (`/system/df`), prune.

use std::collections::BTreeMap;

use nem_core::{VolumeDetail, VolumeSummary, VolumeUsage, VolumesRemoved};
use serde::Deserialize;
use serde_json::Value;

use crate::DockerError;
use crate::parse::unix_from_rfc3339;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawVolume {
    name: String,
    #[serde(default)]
    driver: String,
    #[serde(default)]
    mountpoint: String,
    #[serde(default)]
    created_at: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    labels: Option<BTreeMap<String, String>>,
    #[serde(default)]
    options: Option<BTreeMap<String, String>>,
    #[serde(default)]
    usage_data: Option<RawUsage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawUsage {
    #[serde(default = "minus_one")]
    size: i64,
    #[serde(default = "minus_one")]
    ref_count: i64,
}

fn minus_one() -> i64 {
    -1
}

fn summary(raw: &RawVolume) -> VolumeSummary {
    VolumeSummary::new(
        raw.name.clone(),
        raw.driver.clone(),
        raw.mountpoint.clone(),
        unix_from_rfc3339(&raw.created_at).unwrap_or(0),
        raw.scope.clone(),
        raw.labels.clone().unwrap_or_default(),
    )
}

/// `GET /volumes`: `{"Volumes": [...] | null, "Warnings": ...}`.
pub fn list_from_json(body: &[u8]) -> Result<Vec<VolumeSummary>, DockerError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Raw {
        #[serde(default)]
        volumes: Option<Vec<RawVolume>>,
    }
    let raw: Raw = serde_json::from_slice(body)?;
    Ok(raw
        .volumes
        .unwrap_or_default()
        .iter()
        .map(summary)
        .collect())
}

/// `GET /volumes/{name}` (and the answer of `POST /volumes/create`).
pub fn detail_from_json(body: &[u8]) -> Result<VolumeDetail, DockerError> {
    let v: Value = serde_json::from_slice(body)?;
    let raw: RawVolume = serde_json::from_value(v.clone())?;
    Ok(VolumeDetail {
        volume: summary(&raw),
        options: raw.options.unwrap_or_default(),
        raw: serde_json::to_string_pretty(&v)?,
    })
}

/// The `Volumes` part of `GET /system/df`. -1 means "not measured".
pub fn usage_from_df(body: &[u8]) -> Result<Vec<VolumeUsage>, DockerError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Raw {
        #[serde(default)]
        volumes: Option<Vec<RawVolume>>,
    }
    let raw: Raw = serde_json::from_slice(body)?;
    Ok(raw
        .volumes
        .unwrap_or_default()
        .into_iter()
        .map(|v| {
            let usage = v.usage_data.as_ref();
            VolumeUsage {
                size: usage.and_then(|u| u64::try_from(u.size).ok()),
                ref_count: usage.and_then(|u| u32::try_from(u.ref_count).ok()),
                name: v.name,
            }
        })
        .collect())
}

/// `POST /volumes/prune`: `{"VolumesDeleted": [...] | null, "SpaceReclaimed": n}`.
pub fn pruned_from_json(body: &[u8]) -> Result<VolumesRemoved, DockerError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Raw {
        #[serde(default)]
        volumes_deleted: Option<Vec<String>>,
        #[serde(default)]
        space_reclaimed: u64,
    }
    let raw: Raw = serde_json::from_slice(body)?;
    Ok(VolumesRemoved {
        deleted: raw.volumes_deleted.unwrap_or_default(),
        space_reclaimed: raw.space_reclaimed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_volumes() {
        let list = list_from_json(
            br#"{"Volumes": [
              {"Name": "shop-api_uploads", "Driver": "local",
               "Mountpoint": "/var/lib/docker/volumes/shop-api_uploads/_data",
               "CreatedAt": "2024-12-16T10:00:00+07:00", "Scope": "local",
               "Labels": {"com.docker.compose.project": "shop-api", "com.docker.compose.volume": "uploads"},
               "Options": null},
              {"Name": "9c1e5d0f2a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5",
               "Driver": "local", "Mountpoint": "/x", "CreatedAt": "", "Scope": "local", "Labels": null}
            ], "Warnings": null}"#,
        )
        .unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].compose_project.as_deref(), Some("shop-api"));
        assert_eq!(list[0].created, 1_734_318_000);
        assert!(!list[0].anonymous);
        assert!(list[1].anonymous);
        assert_eq!(list[1].created, 0);
        assert!(list_from_json(br#"{"Volumes": null}"#).unwrap().is_empty());
    }

    #[test]
    fn inspects_a_volume() {
        let d = detail_from_json(
            br#"{"Name": "nfs-media", "Driver": "local", "Mountpoint": "/m", "CreatedAt": "2024-12-16T03:00:00Z",
                 "Scope": "local", "Labels": {"com.docker.volume.anonymous": ""},
                 "Options": {"type": "nfs", "o": "addr=10.0.0.5,rw", "device": ":/export/media"}}"#,
        )
        .unwrap();
        assert!(d.volume.anonymous, "labelled anonymous");
        assert_eq!(d.options["type"], "nfs");
        assert!(d.raw.contains("\"Mountpoint\""));
    }

    #[test]
    fn reads_sizes_and_prune() {
        let usage = usage_from_df(
            br#"{"LayersSize": 1, "Volumes": [
              {"Name": "a", "UsageData": {"Size": 2048, "RefCount": 1}},
              {"Name": "b", "UsageData": {"Size": -1, "RefCount": -1}},
              {"Name": "c"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(usage[0].size, Some(2048));
        assert_eq!(usage[0].ref_count, Some(1));
        assert_eq!((usage[1].size, usage[1].ref_count), (None, None));
        assert_eq!(usage[2].size, None);

        let p =
            pruned_from_json(br#"{"VolumesDeleted": ["a", "b"], "SpaceReclaimed": 10}"#).unwrap();
        assert_eq!(p.deleted, ["a", "b"]);
        assert_eq!(p.space_reclaimed, 10);
        let none = pruned_from_json(br#"{"VolumesDeleted": null, "SpaceReclaimed": 0}"#).unwrap();
        assert!(none.deleted.is_empty());
    }
}

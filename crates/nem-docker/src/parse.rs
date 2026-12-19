//! Engine API JSON → `nem-core` models.

use std::collections::BTreeMap;

use nem_core::{
    ComposeRef, ContainerNetwork, ContainerState, ContainerSummary, DiskPart, DiskUsage,
    DockerEvent, ImageSummary, PortMapping, VolumeMount,
};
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
    #[serde(rename = "ImageID", default)]
    image_id: String,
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
    #[serde(default)]
    mounts: Option<Vec<RawMount>>,
    #[serde(default)]
    network_settings: Option<RawNetworkSettings>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawNetworkSettings {
    #[serde(default)]
    networks: Option<BTreeMap<String, RawContainerNetwork>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawContainerNetwork {
    #[serde(rename = "NetworkID", default)]
    network_id: String,
    #[serde(rename = "IPAddress", default)]
    ip_address: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawMount {
    #[serde(rename = "Type", default)]
    kind: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    destination: String,
    #[serde(rename = "RW", default = "yes")]
    rw: bool,
}

fn yes() -> bool {
    true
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
    #[serde(rename = "NCPU", default)]
    pub ncpu: u32,
    #[serde(default)]
    pub mem_total: u64,
    #[serde(default)]
    pub docker_root_dir: String,
    /// The daemon's clock, RFC 3339 (`2024-12-19T10:21:00.123456789+07:00`).
    #[serde(default)]
    pub system_time: String,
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
        image_id: raw.image_id,
        state: ContainerState::from_docker(&raw.state),
        status: raw.status,
        created: raw.created,
        ports,
        stats: None,
        volumes: raw
            .mounts
            .unwrap_or_default()
            .into_iter()
            .filter(|m| m.kind == "volume")
            .filter_map(|m| {
                Some(VolumeMount {
                    name: m.name.filter(|n| !n.is_empty())?,
                    destination: m.destination,
                    read_only: !m.rw,
                })
            })
            .collect(),
        networks: raw
            .network_settings
            .and_then(|n| n.networks)
            .unwrap_or_default()
            .into_iter()
            .map(|(name, n)| ContainerNetwork {
                name,
                network_id: n.network_id,
                ip: (!n.ip_address.is_empty()).then_some(n.ip_address),
            })
            .collect(),
    }
}

// ----- images -----

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawImage {
    id: String,
    #[serde(default)]
    repo_tags: Option<Vec<String>>,
    #[serde(default)]
    size: i64,
    #[serde(default)]
    created: i64,
    /// -1 unless the daemon was asked to count (always counted by /system/df).
    #[serde(default = "minus_one")]
    containers: i64,
    #[serde(default)]
    shared_size: i64,
}

fn minus_one() -> i64 {
    -1
}

fn known(n: i64) -> Option<u64> {
    u64::try_from(n).ok()
}

fn image_summary(raw: &RawImage) -> ImageSummary {
    ImageSummary {
        id: raw.id.clone(),
        tags: raw.repo_tags.clone().unwrap_or_default(),
        size: known(raw.size).unwrap_or(0),
        created: raw.created,
        containers: known(raw.containers).map(|n| n as u32),
    }
}

/// `GET /images/json`.
pub fn images_from_json(body: &[u8]) -> Result<Vec<ImageSummary>, DockerError> {
    let raw: Vec<RawImage> = serde_json::from_slice(body)?;
    Ok(raw.iter().map(image_summary).collect())
}

// ----- system df -----

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawDf {
    #[serde(default)]
    layers_size: i64,
    #[serde(default)]
    images: Option<Vec<RawImage>>,
    #[serde(default)]
    containers: Option<Vec<RawDfContainer>>,
    #[serde(default)]
    volumes: Option<Vec<RawDfVolume>>,
    #[serde(default)]
    build_cache: Option<Vec<RawDfCache>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawDfContainer {
    #[serde(default)]
    size_rw: i64,
    #[serde(default)]
    state: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawDfVolume {
    usage_data: Option<RawUsage>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawUsage {
    #[serde(default = "minus_one")]
    size: i64,
    #[serde(default = "minus_one")]
    ref_count: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawDfCache {
    #[serde(default)]
    size: i64,
    #[serde(default)]
    in_use: bool,
    #[serde(default)]
    shared: bool,
}

/// `GET /system/df`, summed the way `docker system df` does it.
pub fn disk_usage_from_json(body: &[u8]) -> Result<DiskUsage, DockerError> {
    let raw: RawDf = serde_json::from_slice(body)?;

    let images = raw.images.unwrap_or_default();
    let total = known(raw.layers_size).unwrap_or(0);
    // Space only used images need: their size minus layers shared with others.
    let used: u64 = images
        .iter()
        .filter(|i| i.containers > 0)
        .map(|i| known(i.size - i.shared_size.max(0)).unwrap_or(0))
        .sum();
    let images = DiskPart {
        count: images.len() as u32,
        size: total,
        reclaimable: total.saturating_sub(used),
    };

    let containers = raw.containers.unwrap_or_default();
    let containers = DiskPart {
        count: containers.len() as u32,
        size: containers.iter().filter_map(|c| known(c.size_rw)).sum(),
        reclaimable: containers
            .iter()
            .filter(|c| c.state != "running")
            .filter_map(|c| known(c.size_rw))
            .sum(),
    };

    let volumes = raw.volumes.unwrap_or_default();
    let usage = |v: &RawDfVolume| v.usage_data.as_ref().and_then(|u| known(u.size));
    let volumes = DiskPart {
        count: volumes.len() as u32,
        size: volumes.iter().filter_map(usage).sum(),
        reclaimable: volumes
            .iter()
            .filter(|v| v.usage_data.as_ref().is_some_and(|u| u.ref_count == 0))
            .filter_map(usage)
            .sum(),
    };

    let cache = raw.build_cache.unwrap_or_default();
    let build_cache = DiskPart {
        count: cache.len() as u32,
        size: cache.iter().filter_map(|c| known(c.size)).sum(),
        reclaimable: cache
            .iter()
            .filter(|c| !c.in_use && !c.shared)
            .filter_map(|c| known(c.size))
            .sum(),
    };

    Ok(DiskUsage {
        images,
        containers,
        volumes,
        build_cache,
    })
}

// ----- events -----

#[derive(Debug, Deserialize)]
struct RawEvent {
    #[serde(rename = "Type", default)]
    kind: Option<String>,
    #[serde(rename = "Action", default)]
    action: Option<String>,
    #[serde(rename = "Actor", default)]
    actor: Option<RawActor>,
    #[serde(default)]
    time: i64,
    #[serde(rename = "timeNano", default)]
    time_nano: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
struct RawActor {
    #[serde(rename = "ID", default)]
    id: Option<String>,
    #[serde(rename = "Attributes", default)]
    attributes: Option<BTreeMap<String, String>>,
}

/// `GET /events?until=…`: one JSON object per line, oldest first.
/// Returns them newest first.
pub fn events_from_json(body: &[u8]) -> Result<Vec<DockerEvent>, DockerError> {
    let mut out = Vec::new();
    for item in serde_json::Deserializer::from_slice(body).into_iter::<RawEvent>() {
        let raw = item?;
        let kind = raw.kind.unwrap_or_default();
        let action = raw.action.unwrap_or_default();
        let actor = raw.actor.unwrap_or_default();
        let actor_id = actor.id.unwrap_or_default();
        let mut attrs = actor.attributes.unwrap_or_default();
        let name = attrs.remove("name").unwrap_or_else(|| {
            if kind == "container" {
                actor_id.chars().take(12).collect()
            } else {
                actor_id.clone()
            }
        });
        out.push(DockerEvent {
            time: raw.time,
            time_nano: raw.time_nano.map(|n| n.to_string()),
            exit_code: attrs.get("exitCode").and_then(|c| c.parse().ok()),
            kind,
            action,
            actor_id,
            name,
            attributes: attrs,
        });
    }
    out.reverse();
    Ok(out)
}

/// Unix seconds of an RFC 3339 time such as Docker's `SystemTime`
/// (`2024-12-19T10:21:00.123456789+07:00` or `…Z`).
pub fn unix_from_rfc3339(s: &str) -> Option<i64> {
    let num = |r: &str| r.parse::<i64>().ok();
    let (date, rest) = s.split_once('T')?;
    let mut d = date.splitn(3, '-');
    let (y, mo, day) = (num(d.next()?)?, num(d.next()?)?, num(d.next()?)?);
    let (h, mi, sec) = (
        num(rest.get(0..2)?)?,
        num(rest.get(3..5)?)?,
        num(rest.get(6..8)?)?,
    );

    let zone = &rest[8..];
    let zone = zone.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match zone {
        "Z" | "z" => 0,
        z if z.len() == 6 && (z.starts_with('+') || z.starts_with('-')) => {
            let sign = if z.starts_with('-') { -1 } else { 1 };
            sign * (num(&z[1..3])? * 3600 + num(&z[4..6])? * 60)
        }
        _ => return None,
    };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&day) {
        return None;
    }

    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + sec - offset)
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
        "Mounts": [
          {"Type": "volume", "Name": "shop-api_uploads", "Destination": "/app/uploads", "RW": true},
          {"Type": "volume", "Name": "cache", "Destination": "/cache", "RW": false},
          {"Type": "bind", "Source": "/srv/shop-api/config", "Destination": "/app/config", "RW": false}
        ],
        "NetworkSettings": {"Networks": {
          "shop-api_default": {"NetworkID": "7d2c", "IPAddress": "172.20.0.4", "Gateway": "172.20.0.1"},
          "proxy": {"NetworkID": "9e1a", "IPAddress": ""}
        }},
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
        assert_eq!(api.volumes.len(), 2, "bind mounts are left out");
        assert_eq!(api.volumes[0].name, "shop-api_uploads");
        assert!(!api.volumes[0].read_only);
        assert!(api.volumes[1].read_only);
        assert_eq!(api.networks.len(), 2);
        assert_eq!(api.networks[0].name, "proxy");
        assert_eq!(api.networks[0].ip, None);
        assert_eq!(api.networks[1].network_id, "7d2c");
        assert_eq!(api.networks[1].ip.as_deref(), Some("172.20.0.4"));

        let backup = &list[1];
        assert_eq!(backup.state, ContainerState::Exited);
        assert_eq!(backup.exit_code, Some(1));
        assert!(backup.compose.is_none());
        assert!(backup.volumes.is_empty());
        assert!(backup.networks.is_empty());
    }

    #[test]
    fn rejects_non_list() {
        assert!(containers_from_json(br#"{"message":"nope"}"#).is_err());
    }

    #[test]
    fn parses_images_and_dangling() {
        let list = images_from_json(
            br#"[{"Id":"sha256:a","RepoTags":["nginx:1.27"],"Size":190000000,"Created":1,"Containers":-1},
                {"Id":"sha256:b","RepoTags":null,"Size":5,"Created":2},
                {"Id":"sha256:c","RepoTags":["<none>:<none>"],"Size":7,"Created":3,"Containers":0}]"#,
        )
        .unwrap();
        assert_eq!(list[0].containers, None);
        assert!(!list[0].is_dangling());
        assert!(list[1].is_dangling());
        assert!(list[2].is_dangling());
        assert_eq!(list[2].containers, Some(0));
    }

    #[test]
    fn sums_system_df_like_the_cli() {
        let df = disk_usage_from_json(
            br#"{
              "LayersSize": 1000,
              "Images": [
                {"Id":"a","Size":600,"SharedSize":100,"Containers":2},
                {"Id":"b","Size":400,"SharedSize":100,"Containers":0}
              ],
              "Containers": [
                {"SizeRw":10,"State":"running"},
                {"SizeRw":5,"State":"exited"}
              ],
              "Volumes": [
                {"UsageData":{"Size":300,"RefCount":1}},
                {"UsageData":{"Size":200,"RefCount":0}},
                {"UsageData":{"Size":-1,"RefCount":-1}}
              ],
              "BuildCache": [
                {"Size":50,"InUse":false,"Shared":false},
                {"Size":20,"InUse":true,"Shared":false}
              ]
            }"#,
        )
        .unwrap();
        assert_eq!(
            df.images,
            DiskPart {
                count: 2,
                size: 1000,
                reclaimable: 500
            }
        );
        assert_eq!(
            df.containers,
            DiskPart {
                count: 2,
                size: 15,
                reclaimable: 5
            }
        );
        assert_eq!(
            df.volumes,
            DiskPart {
                count: 3,
                size: 500,
                reclaimable: 200
            }
        );
        assert_eq!(
            df.build_cache,
            DiskPart {
                count: 2,
                size: 70,
                reclaimable: 50
            }
        );
        assert_eq!(df.total(), 1585);
        assert_eq!(df.reclaimable(), 755);
    }

    #[test]
    fn parses_event_stream_newest_first() {
        let body = concat!(
            r#"{"Type":"image","Action":"pull","Actor":{"ID":"nginx:1.27","Attributes":{"name":"nginx"}},"time":100,"timeNano":100000000001}"#,
            "\n",
            r#"{"Type":"container","Action":"die","Actor":{"ID":"abcdef0123456789","Attributes":{"name":"web","exitCode":"1","image":"nginx:1.27"}},"time":200,"timeNano":200000000002}"#,
            "\n",
            r#"{"Type":"container","Action":"start","Actor":{"ID":"abcdef0123456789","Attributes":{}},"time":300}"#,
            "\n"
        );
        let events = events_from_json(body.as_bytes()).unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].name, "abcdef012345");
        assert_eq!(events[0].actor_id, "abcdef0123456789");
        assert_eq!(events[0].time_nano, None);
        assert_eq!(events[1].action, "die");
        assert_eq!(events[1].exit_code, Some(1));
        assert_eq!(events[1].time_nano.as_deref(), Some("200000000002"));
        assert_eq!(
            events[1].attributes.get("image").map(String::as_str),
            Some("nginx:1.27")
        );
        assert_eq!(events[2].name, "nginx");
        assert_eq!(events[2].actor_id, "nginx:1.27");
        assert!(events_from_json(b"").unwrap().is_empty());
    }

    #[test]
    fn parses_rfc3339() {
        assert_eq!(unix_from_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            unix_from_rfc3339("2024-12-19T10:21:00.123456789Z"),
            Some(1_734_603_660)
        );
        assert_eq!(
            unix_from_rfc3339("2024-12-19T17:21:00.5+07:00"),
            Some(1_734_603_660)
        );
        assert_eq!(
            unix_from_rfc3339("2000-02-29T00:00:00-01:30"),
            Some(951_787_800)
        );
        assert_eq!(unix_from_rfc3339("yesterday"), None);
    }
}

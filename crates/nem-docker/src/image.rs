//! Parsing for one image: inspect, history, pull progress, remove / prune.

use std::collections::BTreeMap;

use nem_core::{ImageDetail, ImageLayer, ImagesRemoved, PullResult};
use serde::Deserialize;
use serde_json::Value;

use crate::DockerError;
use crate::parse::unix_from_rfc3339;

fn str_at<'a>(v: &'a Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer)?.as_str().filter(|s| !s.is_empty())
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Keys of a JSON object (`ExposedPorts`, `Volumes`), sorted.
fn keys(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default()
}

/// `GET /images/{name}/json` plus `GET /images/{name}/history`.
pub fn detail_from_json(inspect: &[u8], history: &[u8]) -> Result<ImageDetail, DockerError> {
    let v: Value = serde_json::from_slice(inspect)?;

    let platform = [
        str_at(&v, "/Os"),
        str_at(&v, "/Architecture"),
        str_at(&v, "/Variant"),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("/");

    let labels: BTreeMap<String, String> = v
        .pointer("/Config/Labels")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();

    Ok(ImageDetail {
        id: str_at(&v, "/Id").unwrap_or_default().to_owned(),
        tags: strings(v.get("RepoTags"))
            .into_iter()
            .filter(|t| t != "<none>:<none>")
            .collect(),
        digests: strings(v.get("RepoDigests"))
            .into_iter()
            .filter(|d| !d.starts_with("<none>@"))
            .collect(),
        created: str_at(&v, "/Created")
            .and_then(unix_from_rfc3339)
            .unwrap_or(0),
        size: v.get("Size").and_then(Value::as_u64).unwrap_or(0),
        platform,
        author: str_at(&v, "/Author").map(str::to_owned),
        entrypoint: strings(v.pointer("/Config/Entrypoint")),
        cmd: strings(v.pointer("/Config/Cmd")),
        working_dir: str_at(&v, "/Config/WorkingDir").map(str::to_owned),
        user: str_at(&v, "/Config/User").map(str::to_owned),
        env: strings(v.pointer("/Config/Env")),
        exposed_ports: keys(v.pointer("/Config/ExposedPorts")),
        volumes: keys(v.pointer("/Config/Volumes")),
        labels,
        layer_count: v
            .pointer("/RootFS/Layers")
            .and_then(Value::as_array)
            .map_or(0, |a| a.len() as u32),
        history: history_from_json(history)?,
        raw: serde_json::to_string_pretty(&v)?,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawLayer {
    #[serde(default)]
    created: i64,
    #[serde(default)]
    created_by: String,
    #[serde(default)]
    size: i64,
    #[serde(default)]
    comment: String,
}

/// `GET /images/{name}/history`, newest step first.
pub fn history_from_json(body: &[u8]) -> Result<Vec<ImageLayer>, DockerError> {
    let raw: Vec<RawLayer> = serde_json::from_slice(body)?;
    Ok(raw
        .into_iter()
        .map(|l| ImageLayer {
            created: l.created,
            created_by: clean_step(&l.created_by),
            size: u64::try_from(l.size).unwrap_or(0),
            comment: Some(l.comment).filter(|c| !c.is_empty()),
        })
        .collect())
}

/// Legacy builders write `/bin/sh -c #(nop)  CMD ["nginx"]` for metadata
/// steps; show them as `CMD ["nginx"]`, like BuildKit does.
fn clean_step(s: &str) -> String {
    let s = s.trim();
    match s.split_once("#(nop)") {
        Some((_, rest)) => rest.trim().to_owned(),
        None => s.to_owned(),
    }
}

/// The JSON-lines progress stream of `POST /images/create`. The daemon
/// answers 200 as soon as the pull starts, so a failure only shows up as
/// an `error` line in the stream.
pub fn pull_result_from_stream(reference: &str, body: &[u8]) -> Result<PullResult, DockerError> {
    let mut last_status = String::new();
    for line in body.split(|&b| b == b'\n') {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if let Some(message) = str_at(&v, "/errorDetail/message").or_else(|| str_at(&v, "/error")) {
            return Err(pull_error(message));
        }
        // Per-layer lines ("Downloading", "Pull complete") carry an id;
        // the summary lines at the end do not.
        if v.get("id").is_none() {
            if let Some(status) = str_at(&v, "/status") {
                last_status = status.to_owned();
            }
        }
    }
    Ok(PullResult {
        reference: reference.to_owned(),
        up_to_date: last_status.contains("Image is up to date"),
        status: last_status,
    })
}

/// "manifest unknown", "pull access denied … does not exist" → 404, so
/// the UI can say the image was not found; anything else → 500.
fn pull_error(message: &str) -> DockerError {
    let m = message.to_ascii_lowercase();
    let not_found = ["not found", "manifest unknown", "does not exist"]
        .iter()
        .any(|s| m.contains(s));
    DockerError::Api {
        status: if not_found { 404 } else { 500 },
        message: message.to_owned(),
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
struct RawDeleted {
    #[serde(default)]
    untagged: Option<String>,
    #[serde(default)]
    deleted: Option<String>,
}

fn collect(items: Vec<RawDeleted>, space_reclaimed: u64) -> ImagesRemoved {
    let mut out = ImagesRemoved {
        space_reclaimed,
        ..Default::default()
    };
    for i in items {
        out.untagged.extend(i.untagged);
        out.deleted.extend(i.deleted);
    }
    out
}

/// `DELETE /images/{name}`: `[{"Untagged": …}, {"Deleted": …}]`.
pub fn removed_from_json(body: &[u8]) -> Result<ImagesRemoved, DockerError> {
    let items: Vec<RawDeleted> = serde_json::from_slice(body)?;
    Ok(collect(items, 0))
}

/// `POST /images/prune`: `{"ImagesDeleted": [...] | null, "SpaceReclaimed": n}`.
pub fn pruned_from_json(body: &[u8]) -> Result<ImagesRemoved, DockerError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Raw {
        #[serde(default)]
        images_deleted: Option<Vec<RawDeleted>>,
        #[serde(default)]
        space_reclaimed: u64,
    }
    let raw: Raw = serde_json::from_slice(body)?;
    Ok(collect(
        raw.images_deleted.unwrap_or_default(),
        raw.space_reclaimed,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspects_an_image_with_history() {
        let inspect = br#"{
          "Id": "sha256:4f2a",
          "RepoTags": ["nginx:1.27", "nginx:latest"],
          "RepoDigests": ["nginx@sha256:beef"],
          "Created": "2024-12-16T10:00:00.123456789Z",
          "Size": 192000000,
          "Os": "linux", "Architecture": "arm64", "Variant": "v8",
          "Author": "",
          "Config": {
            "Env": ["PATH=/usr/bin", "NGINX_VERSION=1.27.3"],
            "Cmd": ["nginx", "-g", "daemon off;"],
            "Entrypoint": ["/docker-entrypoint.sh"],
            "ExposedPorts": {"80/tcp": {}},
            "Volumes": null,
            "WorkingDir": "",
            "Labels": {"maintainer": "NGINX"}
          },
          "RootFS": {"Type": "layers", "Layers": ["sha256:a", "sha256:b", "sha256:c"]}
        }"#;
        let history = br#"[
          {"Id": "sha256:4f2a", "Created": 1734343200, "CreatedBy": "/bin/sh -c #(nop)  CMD [\"nginx\" \"-g\" \"daemon off;\"]", "Size": 0, "Comment": ""},
          {"Id": "<missing>", "Created": 1734343100, "CreatedBy": "RUN /bin/sh -c apt-get install -y nginx # buildkit", "Size": 120000000, "Comment": "buildkit.dockerfile.v0"}
        ]"#;
        let d = detail_from_json(inspect, history).unwrap();
        assert_eq!(d.tags, ["nginx:1.27", "nginx:latest"]);
        assert_eq!(d.digests, ["nginx@sha256:beef"]);
        assert_eq!(d.created, 1_734_343_200);
        assert_eq!(d.platform, "linux/arm64/v8");
        assert_eq!(d.author, None);
        assert_eq!(d.working_dir, None);
        assert_eq!(d.exposed_ports, ["80/tcp"]);
        assert!(d.volumes.is_empty());
        assert_eq!(d.layer_count, 3);
        assert_eq!(d.history.len(), 2);
        assert_eq!(
            d.history[0].created_by,
            r#"CMD ["nginx" "-g" "daemon off;"]"#
        );
        assert_eq!(d.history[1].size, 120_000_000);
        assert_eq!(
            d.history[1].comment.as_deref(),
            Some("buildkit.dockerfile.v0")
        );
    }

    #[test]
    fn dangling_image_has_no_tags() {
        let inspect = br#"{"Id":"sha256:1","RepoTags":[],"RepoDigests":["<none>@<none>"],"Created":"2024-12-16T10:00:00Z","Size":1,"Os":"linux","Architecture":"amd64","Config":{}}"#;
        let d = detail_from_json(inspect, b"[]").unwrap();
        assert!(d.tags.is_empty() && d.digests.is_empty());
        assert_eq!(d.platform, "linux/amd64");
    }

    #[test]
    fn reads_pull_outcome_from_the_stream() {
        let fresh = b"{\"status\":\"Pulling from library/nginx\",\"id\":\"1.27\"}\n\
{\"status\":\"Downloading\",\"progressDetail\":{\"current\":1,\"total\":2},\"id\":\"a1\"}\n\
{\"status\":\"Pull complete\",\"progressDetail\":{},\"id\":\"a1\"}\n\
{\"status\":\"Digest: sha256:beef\"}\n\
{\"status\":\"Status: Downloaded newer image for nginx:1.27\"}\n";
        let r = pull_result_from_stream("nginx:1.27", fresh).unwrap();
        assert_eq!(r.status, "Status: Downloaded newer image for nginx:1.27");
        assert!(!r.up_to_date);

        let same = b"{\"status\":\"Pulling from library/nginx\",\"id\":\"1.27\"}\r\n{\"status\":\"Status: Image is up to date for nginx:1.27\"}\r\n";
        assert!(
            pull_result_from_stream("nginx:1.27", same)
                .unwrap()
                .up_to_date
        );

        let missing = br#"{"errorDetail":{"message":"manifest for nginx:nope not found: manifest unknown"},"error":"manifest for nginx:nope not found: manifest unknown"}"#;
        match pull_result_from_stream("nginx:nope", missing) {
            Err(DockerError::Api { status, message }) => {
                assert_eq!(status, 404);
                assert!(message.contains("manifest unknown"));
            }
            other => panic!("{other:?}"),
        }
        let denied = br#"{"error":"toomanyrequests: rate limit"}"#;
        assert!(matches!(
            pull_result_from_stream("x", denied),
            Err(DockerError::Api { status: 500, .. })
        ));
    }

    #[test]
    fn reads_remove_and_prune_answers() {
        let r = removed_from_json(
            br#"[{"Untagged":"nginx:1.27"},{"Untagged":"nginx@sha256:beef"},{"Deleted":"sha256:4f2a"},{"Deleted":"sha256:l1"}]"#,
        )
        .unwrap();
        assert_eq!(r.untagged.len(), 2);
        assert_eq!(r.deleted, ["sha256:4f2a", "sha256:l1"]);

        let p = pruned_from_json(
            br#"{"ImagesDeleted":[{"Deleted":"sha256:1"}],"SpaceReclaimed":4096}"#,
        )
        .unwrap();
        assert_eq!((p.deleted.len(), p.space_reclaimed), (1, 4096));
        let none = pruned_from_json(br#"{"ImagesDeleted":null,"SpaceReclaimed":0}"#).unwrap();
        assert_eq!(none, ImagesRemoved::default());
    }
}

//! One image in depth, and the results of the Images screen's actions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What `GET /images/{name}/json` and `/history` say, trimmed to what the
/// UI shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageDetail {
    pub id: String,
    pub tags: Vec<String>,
    /// `repo@sha256:…` names the image was pulled by.
    pub digests: Vec<String>,
    /// Unix timestamp (seconds) the image was built.
    pub created: i64,
    pub size: u64,
    /// `linux/amd64`, `linux/arm64/v8`, …
    pub platform: String,
    pub author: Option<String>,
    pub entrypoint: Vec<String>,
    pub cmd: Vec<String>,
    pub working_dir: Option<String>,
    pub user: Option<String>,
    pub env: Vec<String>,
    /// `80/tcp`, …
    pub exposed_ports: Vec<String>,
    pub volumes: Vec<String>,
    pub labels: BTreeMap<String, String>,
    /// Filesystem layers (`RootFS.Layers`).
    pub layer_count: u32,
    /// Build steps, newest first, like `docker history`.
    pub history: Vec<ImageLayer>,
    /// The inspect JSON, pretty-printed.
    pub raw: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageLayer {
    /// Unix timestamp (seconds).
    pub created: i64,
    /// The Dockerfile step, e.g. `RUN /bin/sh -c apt-get install …`.
    pub created_by: String,
    /// Bytes this step added; 0 for metadata-only steps (ENV, CMD, …).
    pub size: u64,
    pub comment: Option<String>,
}

/// Outcome of `POST /images/create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullResult {
    /// What was pulled, with the tag filled in (`nginx` → `nginx:latest`).
    pub reference: String,
    /// The daemon's last status line, e.g. `Status: Downloaded newer image for nginx:1.27`.
    pub status: String,
    /// The local copy was already the newest.
    pub up_to_date: bool,
}

/// Outcome of removing or pruning images.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImagesRemoved {
    /// Tags taken off (`repo:tag`).
    pub untagged: Vec<String>,
    /// Image and layer ids deleted from disk.
    pub deleted: Vec<String>,
    /// Bytes freed; only prune reports it.
    pub space_reclaimed: u64,
}

/// Image references (`nginx`, `ghcr.io/nem/api:1.8`, `sha256:…`,
/// `repo@sha256:…`) end up in API paths, so anything outside the reference
/// grammar's characters, or that could change the path, is refused.
pub fn is_valid_image_ref(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 512
        && !s.starts_with(['/', '-', '.', ':', '@'])
        && !s.ends_with(['/', ':', '@'])
        && !s.contains("..")
        && !s.contains("//")
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'/' | b':' | b'@')
        })
}

/// `nginx` → `nginx:latest`; a reference with a tag or a digest is kept.
/// Without a tag the daemon would pull every tag of the repository.
pub fn with_default_tag(reference: &str) -> String {
    let name = reference.rsplit('/').next().unwrap_or(reference);
    if name.contains(':') || reference.contains('@') {
        reference.to_owned()
    } else {
        format!("{reference}:latest")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_refs() {
        for ok in [
            "nginx",
            "nginx:1.27",
            "ghcr.io/nem/shop-api:1.8.2",
            "localhost:5000/app",
            "sha256:4f2a9c",
            "redis@sha256:abc123",
        ] {
            assert!(is_valid_image_ref(ok), "{ok}");
        }
        for bad in [
            "",
            "../containers/x",
            "a/../b",
            "/abs",
            "a//b",
            "nginx?x=1",
            "a b",
            "-rf",
            "nginx:",
            "repo/",
        ] {
            assert!(!is_valid_image_ref(bad), "{bad}");
        }
    }

    #[test]
    fn default_tag_only_when_missing() {
        assert_eq!(with_default_tag("nginx"), "nginx:latest");
        assert_eq!(with_default_tag("nginx:1.27"), "nginx:1.27");
        assert_eq!(
            with_default_tag("localhost:5000/app"),
            "localhost:5000/app:latest"
        );
        assert_eq!(
            with_default_tag("localhost:5000/app:2"),
            "localhost:5000/app:2"
        );
        assert_eq!(with_default_tag("redis@sha256:ab"), "redis@sha256:ab");
    }
}

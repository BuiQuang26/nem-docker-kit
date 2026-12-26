//! Important events kept on the server, for the "saved" source of the Events
//! screen.
//!
//! The daemon remembers only its latest few hundred events, in RAM, and
//! health checks alone fill that with `exec_*`. A small container
//! (`event_store.sh`) follows `GET /events` without them and keeps the
//! latest [`MAX_STORED_EVENTS`] in a volume.
//!
//! The app reads that file once, then only asks the daemon for what
//! happened since: every read of a container's file is an event itself.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use hyper::Method;
use hyper::body::Bytes;
use nem_core::{DockerEvent, EventStoreState, EventStoreStatus, LogsQuery};
use serde::Deserialize;
use serde_json::json;

use crate::http::percent_encode;
use crate::{
    ALL_EVENT_KINDS, Connector, DockerApi, DockerError, HttpDocker, IMPORTANT_EVENTS,
    MAX_STORED_EVENTS, RUN_TIMEOUT_SECS, parse, run,
};

/// Name of both the container and its volume.
pub const EVENT_STORE_NAME: &str = "nem-events";
/// Has `sh` and an HTTP client that speaks to Unix sockets.
pub const EVENT_STORE_IMAGE: &str = "curlimages/curl:8.24.0";
/// Where rootful Docker listens.
pub const DEFAULT_SOCKET: &str = "/var/run/docker.sock";

const SCRIPT: &str = include_str!("event_store.sh");
const FILE: &str = "/data/events.jsonl";
const LABEL_ROLE: &str = "nem-docker-kit.role";
const ROLE: &str = "event-store";
const LABEL_VERSION: &str = "nem-docker-kit.version";
/// Raise it when the script or the container's settings change: installing
/// again then replaces the container.
const VERSION: &str = "1";
/// The file grows this far past the limit before it is cut, so that a
/// container in a restart loop does not rewrite it on every event.
const SLACK: usize = 100;

/// Asking the daemon again is enough within this time; after a longer pause
/// its RAM may have lost some, so the file is read again.
const CACHE_IDLE: Duration = Duration::from_secs(60);
const CACHE_AGE: Duration = Duration::from_secs(10 * 60);

/// How long a new container gets to show that it cannot reach the daemon.
const SETTLE: Duration = Duration::from_millis(1500);

/// The stored events as last read, newest first.
pub(crate) struct Cache {
    events: Vec<DockerEvent>,
    read_at: Instant,
    synced_at: Instant,
    /// The newest event seen, noise included. Once the daemon has forgotten
    /// it, later ones may be lost as well, and the file is read again.
    last_seen: Option<Box<DockerEvent>>,
}

impl Cache {
    fn is_fresh(&self) -> bool {
        self.synced_at.elapsed() < CACHE_IDLE && self.read_at.elapsed() < CACHE_AGE
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawContainer {
    config: RawLabels,
    state: RawState,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawLabels {
    #[serde(default)]
    labels: Option<std::collections::BTreeMap<String, String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawState {
    #[serde(default)]
    running: bool,
    #[serde(default)]
    paused: bool,
    #[serde(default)]
    restarting: bool,
}

impl RawLabels {
    fn get(&self, key: &str) -> Option<&str> {
        self.labels.as_ref()?.get(key).map(String::as_str)
    }

    fn is_ours(&self) -> bool {
        self.get(LABEL_ROLE) == Some(ROLE)
    }
}

fn not_ours(what: &str) -> DockerError {
    DockerError::Api {
        status: 409,
        message: format!("a {what} named {EVENT_STORE_NAME} exists that this app did not make"),
    }
}

/// `None` for a 404.
fn found<T>(r: Result<T, DockerError>) -> Result<Option<T>, DockerError> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(DockerError::Api { status: 404, .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// `filters` of `GET /events` for what is worth keeping, percent-encoded.
/// `health_status` in it makes the daemon match actions by prefix.
fn filter() -> String {
    percent_encode(&json!({ "type": ALL_EVENT_KINDS, "event": IMPORTANT_EVENTS }).to_string())
}

/// What [`filter`] lets through.
fn is_important(e: &DockerEvent) -> bool {
    ALL_EVENT_KINDS.contains(&e.kind.as_str())
        && IMPORTANT_EVENTS.iter().any(|a| e.action.starts_with(a))
}

/// Body of `POST /containers/create`. The socket gives full control of the
/// daemon; everything else the container could do is taken away.
fn create_body(socket: &str) -> serde_json::Value {
    json!({
        "Image": EVENT_STORE_IMAGE,
        "User": "0:0",
        "Entrypoint": ["/bin/sh", "-c", SCRIPT],
        "Cmd": [],
        "Env": [
            format!("FILTER={}", filter()),
            format!("KEEP={MAX_STORED_EVENTS}"),
            format!("SLACK={SLACK}"),
        ],
        "Labels": { LABEL_ROLE: ROLE, LABEL_VERSION: VERSION },
        "HostConfig": {
            "NetworkMode": "none",
            "ReadonlyRootfs": true,
            "CapDrop": ["ALL"],
            // `label=disable`: SELinux hosts refuse the socket otherwise.
            "SecurityOpt": ["no-new-privileges", "label=disable"],
            "Memory": 64 << 20,
            "PidsLimit": 32,
            "RestartPolicy": { "Name": "unless-stopped" },
            "LogConfig": { "Type": "json-file", "Config": { "max-size": "1m", "max-file": "1" } },
            "Mounts": [
                { "Type": "bind", "Source": socket, "Target": "/docker.sock" },
                { "Type": "volume", "Source": EVENT_STORE_NAME, "Target": "/data" },
            ],
        },
    })
}

/// The file's events, newest first. A line cut short is skipped, and so is
/// one written twice.
fn parse_file(file: &[u8]) -> Vec<DockerEvent> {
    let mut seen = HashSet::new();
    let mut events: Vec<_> = file
        .split(|&b| b == b'\n')
        .rev()
        .filter(|line| !line.is_empty() && seen.insert(*line))
        .filter_map(|line| parse::events_from_json(line).ok()?.pop())
        .take(MAX_STORED_EVENTS)
        .collect();
    events.sort_by_key(|e| std::cmp::Reverse(nanos(e)));
    events
}

fn nanos(e: &DockerEvent) -> i64 {
    e.time_nano
        .as_deref()
        .and_then(|n| n.parse().ok())
        .unwrap_or(e.time.saturating_mul(1_000_000_000))
}

/// Puts `new` in front of `events` (both newest first), without the ones
/// that are there already, and drops the oldest past the limit.
fn merge(events: &mut Vec<DockerEvent>, new: Vec<DockerEvent>) {
    let key = |e: &DockerEvent| (nanos(e), e.action.clone(), e.actor_id.clone());
    let oldest = new.last().map_or(0, nanos);
    let known: HashSet<_> = events
        .iter()
        .take_while(|e| nanos(e) >= oldest)
        .map(key)
        .collect();
    let mut all: Vec<_> = new
        .into_iter()
        .filter(|e| !known.contains(&key(e)))
        .collect();
    all.append(events);
    all.sort_by_key(|e| std::cmp::Reverse(nanos(e)));
    all.truncate(MAX_STORED_EVENTS);
    *events = all;
}

impl<C: Connector> HttpDocker<C> {
    /// The event store's container, or `None` when there is none.
    async fn store_container(&self) -> Result<Option<RawContainer>, DockerError> {
        let path = format!("/containers/{EVENT_STORE_NAME}/json");
        let Some(body) = found(self.versioned_get(&path).await)? else {
            return Ok(None);
        };
        let c: RawContainer = serde_json::from_slice(&body)?;
        if c.config.is_ours() {
            Ok(Some(c))
        } else {
            Err(not_ours("container"))
        }
    }

    async fn store_has_volume(&self) -> Result<bool, DockerError> {
        let path = format!("/volumes/{EVENT_STORE_NAME}");
        let Some(body) = found(self.versioned_get(&path).await)? else {
            return Ok(false);
        };
        if serde_json::from_slice::<RawLabels>(&body)?.is_ours() {
            Ok(true)
        } else {
            Err(not_ours("volume"))
        }
    }

    pub(crate) async fn store_status(&self) -> Result<EventStoreStatus, DockerError> {
        let has_volume = self.store_has_volume().await?;
        let state = match self.store_container().await? {
            None => EventStoreState::Missing,
            Some(c) if c.state.restarting => EventStoreState::Failing,
            Some(c) if c.state.running && !c.state.paused => EventStoreState::Recording,
            Some(_) => EventStoreState::Stopped,
        };
        let error = match state {
            EventStoreState::Failing => Some(self.store_error().await),
            _ => None,
        };
        Ok(EventStoreStatus {
            state,
            has_volume,
            error,
        })
    }

    /// The last thing the container complained about.
    async fn store_error(&self) -> String {
        let query = LogsQuery {
            tail: Some(1),
            ..Default::default()
        };
        self.container_logs(EVENT_STORE_NAME, &query)
            .await
            .ok()
            .and_then(|lines| lines.into_iter().next_back())
            .map_or_else(
                || "the container keeps restarting".to_owned(),
                |line| line.text,
            )
    }

    /// Makes the volume and the container where they are missing, and
    /// starts the container. `socket` is the daemon's socket on the host.
    pub async fn store_install(&self, socket: &str) -> Result<EventStoreStatus, DockerError> {
        let wait = Duration::from_secs(RUN_TIMEOUT_SECS);
        let current = self.store_container().await?;
        let keep = match &current {
            Some(c) if c.config.get(LABEL_VERSION) != Some(VERSION) => false,
            Some(c) => !c.state.restarting,
            None => false,
        };
        if keep {
            if current.is_some_and(|c| c.state.paused) {
                let path = format!("/containers/{EVENT_STORE_NAME}/unpause");
                self.request(Method::POST, &self.versioned(&path).await?)
                    .await?;
            }
        } else {
            if !self.store_has_volume().await? {
                let body = json!({
                    "Name": EVENT_STORE_NAME,
                    "Labels": { LABEL_ROLE: ROLE },
                });
                let path = self.versioned("/volumes/create").await?;
                self.request_with(Method::POST, &path, Bytes::from(body.to_string()))
                    .await?;
            }
            // Before the old container goes: the pull is what may fail.
            let image = format!("/images/{EVENT_STORE_IMAGE}/json");
            if found(self.versioned_get(&image).await)?.is_none() {
                self.pull_image(EVENT_STORE_IMAGE, None).await?;
            }
            if current.is_some() {
                self.remove_container(EVENT_STORE_NAME, true, false).await?;
            }
            let path = self
                .versioned(&format!("/containers/create?name={EVENT_STORE_NAME}"))
                .await?;
            let body = Bytes::from(create_body(socket).to_string());
            let answer = self.request_alone(Method::POST, &path, body, wait).await?;
            run::created_from_json(&answer)?;
        }

        let started = async {
            // 304 when it runs already.
            let path = format!("/containers/{EVENT_STORE_NAME}/start");
            let path = self.versioned(&path).await?;
            self.request_alone(Method::POST, &path, Bytes::new(), wait)
                .await?;
            tokio::time::sleep(SETTLE).await;
            let status = self.store_status().await?;
            match status.error {
                Some(message) => Err(DockerError::Api {
                    status: 500,
                    message,
                }),
                None => Ok(status),
            }
        }
        .await;
        // Only when the daemon said no; see `run_container`.
        if !keep && matches!(started, Err(DockerError::Api { .. })) {
            let _ = self.remove_container(EVENT_STORE_NAME, true, false).await;
        }
        *self.event_store.lock().await = None;
        started
    }

    pub(crate) async fn store_remove(&self, delete_events: bool) -> Result<(), DockerError> {
        *self.event_store.lock().await = None;
        if self.store_container().await?.is_some() {
            self.remove_container(EVENT_STORE_NAME, true, false).await?;
        }
        if delete_events && self.store_has_volume().await? {
            self.remove_volume(EVENT_STORE_NAME).await?;
        }
        Ok(())
    }

    /// The stored events, newest first, and the daemon's clock.
    pub(crate) async fn stored_events(&self) -> Result<(Vec<DockerEvent>, i64), DockerError> {
        let mut slot = self.event_store.lock().await;
        let now = self.daemon_now().await?;
        let since = async |time: i64| {
            let path = format!("/events?since={time}&until={now}");
            parse::events_from_json(&self.versioned_get(&path).await?)
        };
        let mut current = None;
        if let Some(cache) = slot.take().filter(Cache::is_fresh)
            && let Some(last) = &cache.last_seen
        {
            let new = since(last.time).await?;
            if new.contains(last) {
                current = Some((cache, new));
            }
        }
        let (mut cache, mut new) = match current {
            Some(known) => known,
            None => {
                let events = self.read_store().await?;
                // What the container missed or has yet to write.
                let new = since(events.first().map_or(1, |e| e.time)).await?;
                let cache = Cache {
                    events,
                    read_at: Instant::now(),
                    synced_at: Instant::now(),
                    last_seen: None,
                };
                (cache, new)
            }
        };
        if let Some(newest) = new.first() {
            cache.last_seen = Some(Box::new(newest.clone()));
        }
        new.retain(is_important);
        merge(&mut cache.events, new);
        cache.synced_at = Instant::now();
        Ok((slot.insert(cache).events.clone(), now))
    }

    async fn read_store(&self) -> Result<Vec<DockerEvent>, DockerError> {
        if self.store_container().await?.is_none() {
            return Err(DockerError::NoEventStore);
        }
        let mut file = Vec::new();
        // 404: started a moment ago, nothing written yet.
        found(
            self.download_file(EVENT_STORE_NAME, FILE, false, &mut file)
                .await,
        )?;
        Ok(parse_file(&file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(nano: i64, action: &str, id: &str) -> String {
        json!({
            "Type": "container",
            "Action": action,
            "Actor": { "ID": id, "Attributes": { "name": "web" } },
            "time": nano / 1_000_000_000,
            "timeNano": nano,
        })
        .to_string()
    }

    const S: i64 = 1_000_000_000;

    #[test]
    fn reads_a_file_with_bad_lines() {
        let file = [
            line(S, "create", "a"),
            line(2 * S, "start", "a"),
            line(2 * S, "start", "a"),
            "{\"Type\":\"conta".into(),
            line(3 * S, "die", "a"),
            "{\"half".into(),
        ]
        .join("\n");
        let actions: Vec<_> = parse_file(file.as_bytes())
            .into_iter()
            .map(|e| e.action)
            .collect();
        assert_eq!(actions, ["die", "start", "create"]);
        assert!(parse_file(b"").is_empty());
    }

    #[test]
    fn keeps_the_newest_events_only() {
        let file: Vec<_> = (1..=MAX_STORED_EVENTS as i64 + 50)
            .map(|i| line(i * S, "start", "a"))
            .collect();
        let mut events = parse_file(file.join("\n").as_bytes());
        assert_eq!(events.len(), MAX_STORED_EVENTS);
        assert_eq!((events[0].time, events.last().unwrap().time), (1050, 51));

        // One known, one at the same moment as a known one, one new.
        let new = parse_file(
            [
                line(1050 * S, "start", "a"),
                line(1050 * S, "die", "a"),
                line(1051 * S, "start", "a"),
            ]
            .join("\n")
            .as_bytes(),
        );
        merge(&mut events, new);
        assert_eq!(events.len(), MAX_STORED_EVENTS);
        assert_eq!((events[0].time, events.last().unwrap().time), (1051, 53));
        merge(&mut events, Vec::new());
        assert_eq!(events.len(), MAX_STORED_EVENTS);
    }

    #[test]
    fn noise_is_not_stored() {
        // The daemon matches by prefix.
        for noise in [
            "exec_create",
            "exec_start",
            "exec_die",
            "exec_detach",
            "attach",
            "detach",
            "resize",
            "top",
            "archive-path",
            "extract-to-dir",
            "copy",
            "kill",
            "mount",
            "unmount",
        ] {
            assert!(
                !IMPORTANT_EVENTS.iter().any(|e| noise.starts_with(e)),
                "{noise}"
            );
        }
    }

    #[test]
    fn container_is_locked_down() {
        let body = create_body("/run/user/1000/docker.sock");
        let host = &body["HostConfig"];
        assert_eq!(host["NetworkMode"], "none");
        assert_eq!(host["ReadonlyRootfs"], true);
        assert_eq!(host["Mounts"][0]["Source"], "/run/user/1000/docker.sock");
        let labels: RawLabels = serde_json::from_value(body).unwrap();
        assert!(labels.is_ours());
    }
}

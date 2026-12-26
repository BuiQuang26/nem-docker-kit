//! Docker Engine API over any byte stream (HTTP/1.1, keep-alive).
//!
//! The stream comes from a [`Connector`]: an SSH-forwarded Unix socket,
//! `docker system dial-stdio`, or a local socket in tests. One connection is
//! kept open and reused, so each request costs one round trip.

use std::future::Future;
use std::time::Duration;

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::client::conn::http1::{self, SendRequest};
use hyper::header::HeaderValue;
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use nem_core::{
    ContainerAction, ContainerDetail, ContainerRun, ContainerStats, ContainerSummary, DirListing,
    DiskUsage, DockerEvent, EventStoreStatus, EventsPage, EventsQuery, FileContent, ImageDetail,
    ImageSummary, ImagesRemoved, LogLine, LogsQuery, NetworkConnect, NetworkCreate, NetworkDetail,
    NetworkSummary, NetworksRemoved, PullResult, RunResult, ServerInfo, VolumeCreate, VolumeDetail,
    VolumeSummary, VolumeUsage, VolumesRemoved,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Mutex;

use crate::{
    ALLOWED_EVENT_KINDS, DockerApi, DockerError, LISTED_EVENTS, MAX_EVENT_WINDOW_SECS, MAX_EVENTS,
    MAX_LOG_LINES, PRUNE_TIMEOUT_SECS, PULL_TIMEOUT_SECS, RUN_TIMEOUT_SECS, RegistryAuth,
    STOP_TIMEOUT_SECS, Upload, check_container_ref, check_image_ref, check_network_ref,
    check_run_spec, check_volume_name, container, event_store, image, is_noisy_event,
    is_overview_event, network, parse, registry, run, stored_page, volume,
};

/// Opens a fresh byte stream to the Docker daemon.
pub trait Connector: Send + Sync + 'static {
    type Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static;

    fn connect(&self) -> impl Future<Output = Result<Self::Stream, DockerError>> + Send;
}

pub struct HttpDocker<C: Connector> {
    connector: C,
    conn: Mutex<Option<SendRequest<Full<Bytes>>>>,
    /// API version negotiated with the daemon (`ApiVersion` of `/version`).
    api_version: Mutex<Option<String>>,
    pub(crate) timeout: Duration,
    /// Stored events read so far, see [`crate::event_store`].
    pub(crate) event_store: Mutex<Option<event_store::Cache>>,
}

impl<C: Connector> HttpDocker<C> {
    pub fn new(connector: C) -> Self {
        Self {
            connector,
            conn: Mutex::new(None),
            api_version: Mutex::new(None),
            timeout: Duration::from_secs(30),
            event_store: Mutex::new(None),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn connector(&self) -> &C {
        &self.connector
    }

    /// `GET /_ping`: cheapest check that the daemon answers.
    pub async fn ping(&self) -> Result<(), DockerError> {
        let body = self.get("/_ping").await?;
        if body.as_ref() == b"OK" {
            Ok(())
        } else {
            Err(DockerError::Transport(format!(
                "unexpected /_ping answer: {}",
                String::from_utf8_lossy(&body)
            )))
        }
    }

    pub async fn get(&self, path: &str) -> Result<Bytes, DockerError> {
        self.request(Method::GET, path).await
    }

    pub(crate) async fn versioned_get(&self, path: &str) -> Result<Bytes, DockerError> {
        let path = self.versioned(path).await?;
        self.get(&path).await
    }

    /// Path prefixed with the negotiated API version, e.g. `/v1.47/info`.
    pub(crate) async fn versioned(&self, path: &str) -> Result<String, DockerError> {
        if let Some(v) = self.api_version.lock().await.as_ref() {
            return Ok(format!("/v{v}{path}"));
        }
        let version = parse::version_from_json(&self.get("/version").await?)?;
        let prefixed = format!("/v{}{path}", version.api_version);
        *self.api_version.lock().await = Some(version.api_version);
        Ok(prefixed)
    }

    pub(crate) async fn request(&self, method: Method, path: &str) -> Result<Bytes, DockerError> {
        self.request_with(method, path, Bytes::new()).await
    }

    /// A request with a JSON body.
    pub(crate) async fn request_with(
        &self,
        method: Method,
        path: &str,
        body: Bytes,
    ) -> Result<Bytes, DockerError> {
        tokio::time::timeout(self.timeout, self.request_inner(method, path, body))
            .await
            .map_err(|_| DockerError::Transport(format!("{path}: timed out")))?
    }

    /// Unix seconds on the daemon's clock. `until` of `GET /events` must not
    /// be ahead of it, or the stream stays open until then.
    pub(crate) async fn daemon_now(&self) -> Result<i64, DockerError> {
        let info = parse::info_from_json(&self.versioned_get("/info").await?)?;
        parse::unix_from_rfc3339(&info.system_time).ok_or_else(|| {
            DockerError::Transport(format!("cannot read daemon time {:?}", info.system_time))
        })
    }

    /// Whether the negotiated API version is at least `1.<minor>`.
    async fn api_at_least(&self, minor: u32) -> bool {
        self.api_version
            .lock()
            .await
            .as_deref()
            .and_then(|v| v.strip_prefix("1."))
            .and_then(|m| m.parse::<u32>().ok())
            .is_some_and(|m| m >= minor)
    }

    async fn request_inner(
        &self,
        method: Method,
        path: &str,
        body: Bytes,
    ) -> Result<Bytes, DockerError> {
        let mut conn = self.conn.lock().await;

        // At most one retry: a kept-alive connection may have been closed by
        // the daemon or by a dropped SSH channel. A GET is retried whenever
        // the connection broke; anything else only when the request was
        // never sent, so an action cannot run twice.
        let idempotent = method == Method::GET;
        for attempt in 0..2 {
            let sender = match conn.as_mut() {
                Some(s) if !s.is_closed() => s,
                _ => conn.insert(self.open().await?),
            };
            if sender.ready().await.is_err() {
                *conn = None;
                continue;
            }

            let resp = match sender
                .send_request(build_request(&method, path, body.clone())?)
                .await
            {
                Ok(resp) => resp,
                Err(e) if attempt == 0 && (e.is_canceled() || (idempotent && e.is_closed())) => {
                    *conn = None;
                    continue;
                }
                Err(e) => return Err(DockerError::Transport(format!("{path}: {e}"))),
            };

            return read_response(path, resp).await;
        }
        Err(DockerError::Transport(format!(
            "{path}: connection closed twice"
        )))
    }

    /// A long request (pull, prune) on a connection of its own, so the
    /// shared one stays free for the screens' polling meanwhile. Never
    /// retried: it is not a GET.
    pub(crate) async fn request_alone(
        &self,
        method: Method,
        path: &str,
        body: Bytes,
        timeout: Duration,
    ) -> Result<Bytes, DockerError> {
        let req = build_request(&method, path, body)?;
        self.send_alone(path, req, timeout).await
    }

    async fn send_alone(
        &self,
        path: &str,
        req: Request<Full<Bytes>>,
        timeout: Duration,
    ) -> Result<Bytes, DockerError> {
        let run = async {
            let mut sender = self.open().await?;
            sender
                .ready()
                .await
                .map_err(|e| DockerError::Transport(format!("{path}: {e}")))?;
            let resp = sender
                .send_request(req)
                .await
                .map_err(|e| DockerError::Transport(format!("{path}: {e}")))?;
            read_response(path, resp).await
        };
        tokio::time::timeout(timeout, run)
            .await
            .map_err(|_| DockerError::Transport(format!("{path}: timed out")))?
    }

    pub(crate) async fn open(&self) -> Result<SendRequest<Full<Bytes>>, DockerError> {
        let stream = self.connector.connect().await?;
        let (sender, connection) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| DockerError::Transport(format!("HTTP handshake: {e}")))?;
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                tracing::debug!("docker connection ended: {e}");
            }
        });
        Ok(sender)
    }
}

pub(crate) fn build_request(
    method: &Method,
    path: &str,
    body: Bytes,
) -> Result<Request<Full<Bytes>>, DockerError> {
    let mut req = Request::builder()
        .method(method.clone())
        .uri(path)
        .header(hyper::header::HOST, "docker")
        .header(hyper::header::USER_AGENT, "nem-docker-kit/0.1");
    if !body.is_empty() {
        req = req.header(hyper::header::CONTENT_TYPE, "application/json");
    }
    req.body(Full::new(body))
        .map_err(|e| DockerError::Transport(e.to_string()))
}

pub(crate) async fn read_response(
    path: &str,
    resp: hyper::Response<hyper::body::Incoming>,
) -> Result<Bytes, DockerError> {
    let status = resp.status();
    let body = resp
        .into_body()
        .collect()
        .await
        .map_err(|e| DockerError::Transport(format!("{path}: {e}")))?
        .to_bytes();

    // 304: "already started" / "already stopped".
    if !status.is_success() && status != StatusCode::NOT_MODIFIED {
        return Err(api_error(status, &body));
    }
    Ok(body)
}

fn api_error(status: StatusCode, body: &[u8]) -> DockerError {
    #[derive(serde::Deserialize)]
    struct Msg {
        message: String,
    }
    let message = serde_json::from_slice::<Msg>(body)
        .map(|m| m.message)
        .unwrap_or_else(|_| String::from_utf8_lossy(body).into_owned());
    DockerError::Api {
        status: status.as_u16(),
        message,
    }
}

impl<C: Connector> DockerApi for HttpDocker<C> {
    async fn server_info(&self) -> Result<ServerInfo, DockerError> {
        let version = parse::version_from_json(&self.get("/version").await?)?;
        *self.api_version.lock().await = Some(version.api_version.clone());
        let info_path = format!("/v{}/info", version.api_version);
        let info = parse::info_from_json(&self.get(&info_path).await?)?;
        Ok(ServerInfo {
            docker_version: version.version,
            api_version: version.api_version,
            os: info.operating_system,
            compose_version: None, // not in the Engine API; filled by the caller
            containers_total: info.containers,
            containers_running: info.containers_running,
            images: info.images,
            ncpu: info.ncpu,
            mem_total: info.mem_total,
            docker_root_dir: info.docker_root_dir,
        })
    }

    async fn list_containers(&self, all: bool) -> Result<Vec<ContainerSummary>, DockerError> {
        let path = self
            .versioned(&format!("/containers/json?all={all}"))
            .await?;
        parse::containers_from_json(&self.get(&path).await?)
    }

    async fn list_images(&self) -> Result<Vec<ImageSummary>, DockerError> {
        let path = self.versioned("/images/json").await?;
        parse::images_from_json(&self.get(&path).await?)
    }

    async fn disk_usage(&self) -> Result<DiskUsage, DockerError> {
        let path = self.versioned("/system/df").await?;
        parse::disk_usage_from_json(&self.get(&path).await?)
    }

    async fn recent_events(
        &self,
        limit: usize,
        stored: bool,
    ) -> Result<Vec<DockerEvent>, DockerError> {
        if stored {
            match self.stored_events().await {
                Ok((mut events, _)) => {
                    events.retain(is_overview_event);
                    events.truncate(limit);
                    return Ok(events);
                }
                Err(DockerError::NoEventStore) => {}
                Err(e) => return Err(e),
            }
        }
        let now = self.daemon_now().await?;
        let filters = events_filter();

        // A container in a restart loop logs thousands of events a day, so
        // look at the last hour first and only widen when it is quiet.
        let mut events = Vec::new();
        for window in [3600, 24 * 3600] {
            let path = self
                .versioned(&format!(
                    "/events?since={}&until={now}&filters={filters}",
                    now - window
                ))
                .await?;
            events = parse::events_from_json(&self.get(&path).await?)?;
            if events.len() >= limit {
                break;
            }
        }
        events.truncate(limit);
        Ok(events)
    }

    async fn list_events(&self, query: &EventsQuery) -> Result<EventsPage, DockerError> {
        if query.stored {
            let (events, now) = self.stored_events().await?;
            return Ok(stored_page(events, now, query));
        }
        let now = self.daemon_now().await?;
        let since = match query.since {
            Some(s) => s.clamp(now.saturating_sub(MAX_EVENT_WINDOW_SECS), now),
            None => {
                let window = query
                    .window_secs
                    .unwrap_or(3600)
                    .clamp(60, MAX_EVENT_WINDOW_SECS);
                now.saturating_sub(window)
            }
        };
        let path = match events_kind_filter(&query.kinds) {
            Some(filters) => {
                self.versioned(&format!(
                    "/events?since={since}&until={now}&filters={filters}"
                ))
                .await?
            }
            None => {
                self.versioned(&format!("/events?since={since}&until={now}"))
                    .await?
            }
        };
        let mut events = parse::events_from_json(&self.get(&path).await?)?;
        if let Some(after_nano) = query
            .after_nano
            .as_deref()
            .and_then(|s| s.parse::<i64>().ok())
        {
            events.retain(|e| {
                e.time_nano
                    .as_deref()
                    .and_then(|s| s.parse::<i64>().ok())
                    .map(|n| n > after_nano)
                    .unwrap_or(e.time > since)
            });
        }
        let mut hidden_noisy = 0;
        if !query.include_noisy {
            let before = events.len();
            events.retain(|e| !is_noisy_event(&e.action));
            hidden_noisy = before - events.len();
        }
        let limit = query.limit.unwrap_or(MAX_EVENTS).clamp(1, MAX_EVENTS);
        let truncated = events.len() > limit;
        events.truncate(limit);
        Ok(EventsPage {
            events,
            server_time: now,
            truncated,
            hidden_noisy,
        })
    }

    async fn event_store_status(&self) -> Result<EventStoreStatus, DockerError> {
        self.store_status().await
    }

    async fn install_event_store(&self) -> Result<EventStoreStatus, DockerError> {
        self.store_install(event_store::DEFAULT_SOCKET).await
    }

    async fn remove_event_store(&self, delete_events: bool) -> Result<(), DockerError> {
        self.store_remove(delete_events).await
    }

    async fn container_action(&self, id: &str, action: ContainerAction) -> Result<(), DockerError> {
        check_container_ref(id)?;
        let wait = match action {
            ContainerAction::Stop | ContainerAction::Restart => {
                format!("?t={STOP_TIMEOUT_SECS}")
            }
            _ => String::new(),
        };
        let path = self
            .versioned(&format!("/containers/{id}/{}{wait}", action.api_name()))
            .await?;
        self.request(Method::POST, &path).await.map(drop)
    }

    async fn remove_container(
        &self,
        id: &str,
        force: bool,
        volumes: bool,
    ) -> Result<(), DockerError> {
        check_container_ref(id)?;
        let path = self
            .versioned(&format!("/containers/{id}?force={force}&v={volumes}"))
            .await?;
        self.request(Method::DELETE, &path).await.map(drop)
    }

    async fn inspect_container(&self, id: &str) -> Result<ContainerDetail, DockerError> {
        check_container_ref(id)?;
        container::inspect_from_json(
            &self
                .versioned_get(&format!("/containers/{id}/json"))
                .await?,
        )
    }

    async fn container_logs(
        &self,
        id: &str,
        query: &LogsQuery,
    ) -> Result<Vec<LogLine>, DockerError> {
        check_container_ref(id)?;
        let tail = query.tail.unwrap_or(MAX_LOG_LINES).min(MAX_LOG_LINES);
        let mut path = format!("/containers/{id}/logs?stdout=true&stderr=true&timestamps=true");
        match query.after.as_deref().and_then(container::since_param) {
            // Following: everything after the last line seen.
            Some(since) => path.push_str(&format!("&since={since}&tail={MAX_LOG_LINES}")),
            None => {
                path.push_str(&format!("&tail={tail}"));
                if let Some(since) = query.since {
                    path.push_str(&format!("&since={since}"));
                }
            }
        }
        let mut lines = container::logs_from_bytes(&self.versioned_get(&path).await?);
        // `since` is inclusive: drop what the caller already has.
        if let Some(after) = &query.after {
            lines.retain(|l| l.ts.as_ref().is_none_or(|ts| ts > after));
        }
        Ok(lines)
    }

    async fn run_container(
        &self,
        spec: &ContainerRun,
        auth: Option<&RegistryAuth>,
    ) -> Result<RunResult, DockerError> {
        check_run_spec(spec)?;
        if spec.pull && !spec.image_is_id() {
            self.pull_image(&spec.image, auth).await?;
        }
        let path = match &spec.name {
            Some(n) => format!("/containers/create?name={}", percent_encode(n)),
            None => "/containers/create".to_owned(),
        };
        let path = self.versioned(&path).await?;
        let body = Bytes::from(run::create_body(spec).to_string());
        let wait = Duration::from_secs(RUN_TIMEOUT_SECS);
        let create = || self.request_alone(Method::POST, &path, body.clone(), wait);
        let answer = match create().await {
            Err(e) if run::is_missing_image(&e) && !spec.image_is_id() => {
                self.pull_image(&spec.image, auth).await?;
                create().await?
            }
            other => other?,
        };
        let (id, warnings) = run::created_from_json(&answer)?;

        // Asked before the start: a short `--rm` container may be gone after.
        let name = match &spec.name {
            Some(n) => n.clone(),
            None => match self.inspect_container(&id).await {
                Ok(d) => d.name,
                Err(_) => id.chars().take(12).collect(),
            },
        };
        let start = self.versioned(&format!("/containers/{id}/start")).await?;
        if let Err(e) = self
            .request_alone(Method::POST, &start, Bytes::new(), wait)
            .await
        {
            // Only when the daemon said no: after a broken connection the
            // container may well be running.
            if matches!(e, DockerError::Api { .. })
                && let Err(left) = self.remove_container(&id, false, true).await
            {
                tracing::warn!(container = %id, "could not remove the failed container: {left}");
            }
            return Err(e);
        }
        Ok(RunResult { id, name, warnings })
    }

    async fn container_stats(&self, id: &str) -> Result<ContainerStats, DockerError> {
        check_container_ref(id)?;
        // one-shot: answer at once instead of waiting a second for a second
        // sample; the UI computes CPU % from two polls. Older daemons ignore
        // it and wait.
        container::stats_from_json(
            &self
                .versioned_get(&format!(
                    "/containers/{id}/stats?stream=false&one-shot=true"
                ))
                .await?,
        )
    }

    async fn list_files(&self, id: &str, path: &str) -> Result<DirListing, DockerError> {
        self.files_list(id, path).await
    }

    async fn read_file(&self, id: &str, path: &str) -> Result<FileContent, DockerError> {
        self.files_read(id, path).await
    }

    async fn download_file(
        &self,
        id: &str,
        path: &str,
        directory: bool,
        out: &mut (dyn AsyncWrite + Unpin + Send),
    ) -> Result<(), DockerError> {
        self.files_download(id, path, directory, out).await
    }

    async fn upload_file(&self, id: &str, dir: &str, file: Upload<'_>) -> Result<(), DockerError> {
        self.files_upload(id, dir, file).await
    }

    async fn inspect_image(&self, reference: &str) -> Result<ImageDetail, DockerError> {
        check_image_ref(reference)?;
        let inspect = self
            .versioned_get(&format!("/images/{reference}/json"))
            .await?;
        let history = self
            .versioned_get(&format!("/images/{reference}/history"))
            .await?;
        image::detail_from_json(&inspect, &history)
    }

    async fn pull_image(
        &self,
        reference: &str,
        auth: Option<&RegistryAuth>,
    ) -> Result<PullResult, DockerError> {
        check_image_ref(reference)?;
        let reference = nem_core::with_default_tag(reference);
        let path = self
            .versioned(&format!(
                "/images/create?fromImage={}",
                percent_encode(&reference)
            ))
            .await?;
        let mut req = build_request(&Method::POST, &path, Bytes::new())?;
        if let Some(auth) = auth {
            let mut value = HeaderValue::from_str(&auth.header())
                .map_err(|e| DockerError::Transport(e.to_string()))?;
            value.set_sensitive(true);
            req.headers_mut().insert("X-Registry-Auth", value);
        }
        // The answer is an error status, or an error inside the stream.
        self.send_alone(&path, req, Duration::from_secs(PULL_TIMEOUT_SECS))
            .await
            .and_then(|body| image::pull_result_from_stream(&reference, &body))
            .map_err(|e| match e {
                DockerError::Api { message, .. } if registry::wants_login(&message) => {
                    DockerError::RegistryAuth(message)
                }
                e => e,
            })
    }

    async fn check_registry_login(&self, auth: &RegistryAuth) -> Result<(), DockerError> {
        let path = self.versioned("/auth").await?;
        let body = Bytes::copy_from_slice(auth.json().as_bytes());
        // The daemon asks the registry, which may be slow to answer.
        self.request_alone(Method::POST, &path, body, Duration::from_secs(60))
            .await
            .map(drop)
    }

    async fn remove_image(
        &self,
        reference: &str,
        force: bool,
    ) -> Result<ImagesRemoved, DockerError> {
        check_image_ref(reference)?;
        let path = self
            .versioned(&format!("/images/{reference}?force={force}"))
            .await?;
        image::removed_from_json(&self.request(Method::DELETE, &path).await?)
    }

    async fn prune_images(&self, all: bool) -> Result<ImagesRemoved, DockerError> {
        // dangling=false: every image without a container, tagged or not.
        let filters = serde_json::json!({ "dangling": [(!all).to_string()] }).to_string();
        let path = self
            .versioned(&format!(
                "/images/prune?filters={}",
                percent_encode(&filters)
            ))
            .await?;
        let body = self
            .request_alone(
                Method::POST,
                &path,
                Bytes::new(),
                Duration::from_secs(PRUNE_TIMEOUT_SECS),
            )
            .await?;
        image::pruned_from_json(&body)
    }

    async fn list_volumes(&self) -> Result<Vec<VolumeSummary>, DockerError> {
        volume::list_from_json(&self.versioned_get("/volumes").await?)
    }

    async fn volume_usage(&self) -> Result<Vec<VolumeUsage>, DockerError> {
        // `type` (API 1.42+) skips images, containers and build cache;
        // older daemons ignore it and answer everything.
        let path = self.versioned("/system/df?type=volume").await?;
        let body = self
            .request_alone(
                Method::GET,
                &path,
                Bytes::new(),
                Duration::from_secs(PRUNE_TIMEOUT_SECS),
            )
            .await?;
        volume::usage_from_df(&body)
    }

    async fn inspect_volume(&self, name: &str) -> Result<VolumeDetail, DockerError> {
        check_volume_name(name)?;
        volume::detail_from_json(&self.versioned_get(&format!("/volumes/{name}")).await?)
    }

    async fn create_volume(&self, spec: &VolumeCreate) -> Result<VolumeDetail, DockerError> {
        if let Some(name) = &spec.name {
            check_volume_name(name)?;
        }
        let mut body = serde_json::json!({
            "Labels": spec.labels,
            "DriverOpts": spec.driver_opts,
        });
        if let Some(name) = &spec.name {
            body["Name"] = name.as_str().into();
        }
        if let Some(driver) = &spec.driver {
            body["Driver"] = driver.as_str().into();
        }
        let path = self.versioned("/volumes/create").await?;
        let answer = self
            .request_with(Method::POST, &path, Bytes::from(body.to_string()))
            .await?;
        volume::detail_from_json(&answer)
    }

    async fn remove_volume(&self, name: &str) -> Result<(), DockerError> {
        check_volume_name(name)?;
        let path = self.versioned(&format!("/volumes/{name}")).await?;
        self.request(Method::DELETE, &path).await.map(drop)
    }

    async fn prune_volumes(&self, all: bool) -> Result<VolumesRemoved, DockerError> {
        let mut path = self.versioned("/volumes/prune").await?;
        // Before API 1.42 prune took every unused volume, named ones too,
        // and knew no `all` filter: "anonymous only" cannot be asked for,
        // so refuse it rather than delete named volumes.
        if self.api_at_least(42).await {
            if all {
                let filters = serde_json::json!({ "all": ["true"] }).to_string();
                path.push_str(&format!("?filters={}", percent_encode(&filters)));
            }
        } else if !all {
            return Err(DockerError::Api {
                status: 400,
                message: "this Docker version (API < 1.42) can only prune every unused volume"
                    .into(),
            });
        }
        let body = self
            .request_alone(
                Method::POST,
                &path,
                Bytes::new(),
                Duration::from_secs(PRUNE_TIMEOUT_SECS),
            )
            .await?;
        volume::pruned_from_json(&body)
    }

    async fn list_networks(&self) -> Result<Vec<NetworkSummary>, DockerError> {
        network::list_from_json(&self.versioned_get("/networks").await?)
    }

    async fn inspect_network(&self, network: &str) -> Result<NetworkDetail, DockerError> {
        check_network_ref(network)?;
        network::detail_from_json(
            &self
                .versioned_get(&format!("/networks/{network}?verbose=false"))
                .await?,
        )
    }

    async fn create_network(&self, spec: &NetworkCreate) -> Result<NetworkDetail, DockerError> {
        check_network_ref(&spec.name)?;
        let path = self.versioned("/networks/create").await?;
        let body = network::create_body(spec).to_string();
        let answer = self
            .request_with(Method::POST, &path, Bytes::from(body))
            .await?;
        let id = network::created_id(&answer)?;
        self.inspect_network(&id).await
    }

    async fn remove_network(&self, network: &str) -> Result<(), DockerError> {
        check_network_ref(network)?;
        let path = self.versioned(&format!("/networks/{network}")).await?;
        self.request(Method::DELETE, &path).await.map(drop)
    }

    async fn connect_network(
        &self,
        network: &str,
        spec: &NetworkConnect,
    ) -> Result<(), DockerError> {
        check_network_ref(network)?;
        check_container_ref(&spec.container)?;
        let mut endpoint = serde_json::json!({});
        if !spec.aliases.is_empty() {
            endpoint["Aliases"] = serde_json::json!(spec.aliases);
        }
        if let Some(ip) = &spec.ipv4 {
            endpoint["IPAMConfig"] = serde_json::json!({ "IPv4Address": ip });
        }
        let body = serde_json::json!({ "Container": spec.container, "EndpointConfig": endpoint });
        let path = self
            .versioned(&format!("/networks/{network}/connect"))
            .await?;
        self.request_with(Method::POST, &path, Bytes::from(body.to_string()))
            .await
            .map(drop)
    }

    async fn disconnect_network(
        &self,
        network: &str,
        container: &str,
        force: bool,
    ) -> Result<(), DockerError> {
        check_network_ref(network)?;
        check_container_ref(container)?;
        let body = serde_json::json!({ "Container": container, "Force": force });
        let path = self
            .versioned(&format!("/networks/{network}/disconnect"))
            .await?;
        self.request_with(Method::POST, &path, Bytes::from(body.to_string()))
            .await
            .map(drop)
    }

    async fn prune_networks(&self) -> Result<NetworksRemoved, DockerError> {
        let path = self.versioned("/networks/prune").await?;
        let body = self
            .request_alone(
                Method::POST,
                &path,
                Bytes::new(),
                Duration::from_secs(PRUNE_TIMEOUT_SECS),
            )
            .await?;
        network::pruned_from_json(&body)
    }
}

/// `{"type":["container","image"],"event":[…]}`, percent-encoded.
fn events_filter() -> String {
    let json = serde_json::json!({
        "type": ["container", "image"],
        "event": LISTED_EVENTS,
    })
    .to_string();
    percent_encode(&json)
}

/// `{"type":[…]}`, percent-encoded, validated against `ALLOWED_EVENT_KINDS`.
/// Returns `None` when `kinds` is empty so Docker returns every object type.
fn events_kind_filter(kinds: &[String]) -> Option<String> {
    if kinds.is_empty() {
        return None;
    }
    let filtered: Vec<&str> = kinds
        .iter()
        .filter_map(|k| ALLOWED_EVENT_KINDS.iter().copied().find(|&a| a == k))
        .collect();
    if filtered.is_empty() {
        return None;
    }
    let json = serde_json::json!({ "type": filtered }).to_string();
    Some(percent_encode(&json))
}

/// Percent-encodes everything but RFC 3986 unreserved characters.
pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixStream;

    /// Fake daemon: answers each request on the stream in order.
    struct Canned(std::sync::Mutex<Vec<&'static str>>);

    impl Connector for Canned {
        type Stream = UnixStream;

        async fn connect(&self) -> Result<UnixStream, DockerError> {
            let (client, mut server) =
                UnixStream::pair().map_err(|e| DockerError::Transport(e.to_string()))?;
            let bodies: Vec<_> = std::mem::take(&mut *self.0.lock().unwrap());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                for body in bodies {
                    // One read per request is enough for these tiny GETs.
                    if server.read(&mut buf).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    if server.write_all(resp.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
            Ok(client)
        }
    }

    #[tokio::test]
    async fn reuses_one_connection_for_several_requests() {
        let docker = HttpDocker::new(Canned(std::sync::Mutex::new(vec![
            "OK",
            r#"{"Version":"27.3.1","ApiVersion":"1.47"}"#,
            r#"[{"Id":"abc","Names":["/web"],"Image":"nginx","State":"running","Status":"Up"}]"#,
        ])));
        docker.ping().await.unwrap();
        let list = docker.list_containers(true).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "web");
    }
}

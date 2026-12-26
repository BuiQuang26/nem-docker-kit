//! A connected server: one SSH session plus a Docker API client over it.
//!
//! [`connect`] opens the session, then picks how to reach the daemon:
//! 1. forward the Docker Unix socket (`direct-streamlocal`), or
//! 2. `docker system dial-stdio` (works with rootless Docker and contexts).
//!
//! The CLI fallback (`docker … --format json`, optionally with sudo) is not
//! implemented yet.

pub mod compose;
mod hoststats;
mod probe;

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use nem_core::{
    ActiveTransport, ContainerAction, ContainerDetail, ContainerRun, ContainerStats,
    ContainerSummary, DirListing, DiskUsage, DockerEvent, EventStoreStatus, EventsPage,
    EventsQuery, FileContent, HostStats, ImageDetail, ImageSummary, ImagesRemoved, LogLine,
    LogsQuery, NetworkConnect, NetworkCreate, NetworkDetail, NetworkSummary, NetworksRemoved,
    PullResult, RunResult, ServerInfo, ServerProfile, TransportPreference, VolumeCreate,
    VolumeDetail, VolumeSummary, VolumeUsage, VolumesRemoved,
};
use nem_docker::{
    Connector, DEFAULT_SOCKET, DockerApi, DockerError, HttpDocker, RegistryAuth, Upload,
};
use tokio::io::AsyncWrite;
use tokio::sync::{Mutex, OnceCell};

use nem_ssh::{HostKeyCheck, SshAuth, SshConfig, SshError, SshSession, SshStream, SshTarget};

pub use probe::{HostKeyStatus, ProbeReport, ProbeStep, StepId, StepStatus, probe};

#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    #[error(transparent)]
    Ssh(#[from] SshError),
    #[error(transparent)]
    Docker(#[from] DockerError),
    #[error("cannot reach Docker: socket forward failed ({socket}); dial-stdio failed ({dial})")]
    NoTransport { socket: String, dial: String },
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
}

/// How the Docker API stream is opened on the SSH session.
#[derive(Debug, Clone)]
pub enum DockerTransport {
    SocketForward { path: String },
    DialStdio,
}

impl DockerTransport {
    pub fn active(&self) -> ActiveTransport {
        match self {
            Self::SocketForward { .. } => ActiveTransport::SocketForward,
            Self::DialStdio => ActiveTransport::DialStdio,
        }
    }
}

/// Opens Docker API streams over an existing SSH session.
pub struct SshConnector {
    session: Arc<SshSession>,
    transport: DockerTransport,
}

impl SshConnector {
    pub fn transport(&self) -> &DockerTransport {
        &self.transport
    }
}

impl Connector for SshConnector {
    type Stream = SshStream;

    async fn connect(&self) -> Result<SshStream, DockerError> {
        let stream = match &self.transport {
            DockerTransport::SocketForward { path } => self.session.open_unix_socket(path).await,
            DockerTransport::DialStdio => {
                self.session.exec_stream("docker system dial-stdio").await
            }
        };
        stream.map_err(|e| DockerError::Transport(e.to_string()))
    }
}

/// Where the time went while connecting.
#[derive(Debug, Clone, Copy, Default)]
pub struct ConnectTimings {
    /// TCP + key exchange + authentication.
    pub ssh: Duration,
    /// Choosing a transport and the first `/_ping`.
    pub docker: Duration,
    pub total: Duration,
}

pub struct RemoteHost {
    session: Arc<SshSession>,
    docker: HttpDocker<SshConnector>,
    /// Filled in the background after connecting (it needs the Docker CLI).
    compose_version: Arc<OnceLock<String>>,
    timings: ConnectTimings,
    cpu: Mutex<hoststats::CpuSampler>,
    docker_root: OnceCell<String>,
}

impl RemoteHost {
    pub fn transport(&self) -> ActiveTransport {
        self.docker.connector().transport.active()
    }

    pub fn timings(&self) -> ConnectTimings {
        self.timings
    }

    pub fn host_key_check(&self) -> &HostKeyCheck {
        self.session.host_key_check()
    }

    pub fn host_key_fingerprint(&self) -> &str {
        &self.session.host_key().fingerprint
    }

    pub fn is_closed(&self) -> bool {
        self.session.is_closed()
    }

    pub fn session(&self) -> &SshSession {
        &self.session
    }

    pub fn docker(&self) -> &HttpDocker<SshConnector> {
        &self.docker
    }

    pub async fn disconnect(&self) {
        self.session.disconnect().await;
    }

    /// The daemon's socket on the host, for mounting it in a container.
    async fn docker_socket(&self) -> Result<String, DockerError> {
        if let DockerTransport::SocketForward { path } = &self.docker.connector().transport {
            return Ok(path.clone());
        }
        // Where the CLI connects to, e.g. rootless `/run/user/1000/docker.sock`.
        let out = self
            .session
            .exec("docker context inspect --format '{{.Endpoints.docker.Host}}'")
            .await
            .map_err(|e| DockerError::Transport(e.to_string()))?;
        let host = out.stdout_trimmed();
        if !out.success() || host.is_empty() {
            return Ok(DEFAULT_SOCKET.to_owned());
        }
        match host.strip_prefix("unix://") {
            Some(path) => Ok(path.to_owned()),
            None => Err(DockerError::Api {
                status: 400,
                message: format!("Docker on this server is not on a Unix socket ({host})"),
            }),
        }
    }

    /// CPU / memory of the host and the disk holding `docker_root`.
    ///
    /// Runs one shell command. Hosts without `/proc` (not Linux) give empty
    /// figures rather than an error.
    pub async fn host_stats(&self) -> Result<HostStats, RemoteError> {
        let docker_root = self
            .docker_root
            .get_or_try_init(|| async {
                Ok::<_, DockerError>(self.docker.server_info().await?.docker_root_dir)
            })
            .await?;
        // Holding the lock keeps two polls from interleaving their samples.
        let mut cpu = self.cpu.lock().await;
        let cmd = hoststats::command(docker_root, cpu.needs_two_samples());
        let out = self.session.exec(&cmd).await?;
        let parsed = hoststats::parse(&String::from_utf8_lossy(&out.stdout));
        let percent = cpu.update(&parsed.cpu);
        Ok(hoststats::into_stats(parsed, percent, docker_root))
    }
}

impl DockerApi for RemoteHost {
    async fn server_info(&self) -> Result<ServerInfo, DockerError> {
        let mut info = self.docker.server_info().await?;
        info.compose_version = self.compose_version.get().cloned();
        Ok(info)
    }

    async fn list_containers(&self, all: bool) -> Result<Vec<ContainerSummary>, DockerError> {
        self.docker.list_containers(all).await
    }

    async fn list_images(&self) -> Result<Vec<ImageSummary>, DockerError> {
        self.docker.list_images().await
    }

    async fn disk_usage(&self) -> Result<DiskUsage, DockerError> {
        self.docker.disk_usage().await
    }

    async fn recent_events(
        &self,
        limit: usize,
        stored: bool,
    ) -> Result<Vec<DockerEvent>, DockerError> {
        self.docker.recent_events(limit, stored).await
    }

    async fn list_events(&self, query: &EventsQuery) -> Result<EventsPage, DockerError> {
        self.docker.list_events(query).await
    }

    async fn event_store_status(&self) -> Result<EventStoreStatus, DockerError> {
        self.docker.event_store_status().await
    }

    async fn install_event_store(&self) -> Result<EventStoreStatus, DockerError> {
        let socket = self.docker_socket().await?;
        self.docker.store_install(&socket).await
    }

    async fn remove_event_store(&self, delete_events: bool) -> Result<(), DockerError> {
        self.docker.remove_event_store(delete_events).await
    }

    async fn container_action(&self, id: &str, action: ContainerAction) -> Result<(), DockerError> {
        self.docker.container_action(id, action).await
    }

    async fn remove_container(
        &self,
        id: &str,
        force: bool,
        volumes: bool,
    ) -> Result<(), DockerError> {
        self.docker.remove_container(id, force, volumes).await
    }

    async fn run_container(
        &self,
        spec: &ContainerRun,
        auth: Option<&RegistryAuth>,
    ) -> Result<RunResult, DockerError> {
        self.docker.run_container(spec, auth).await
    }

    async fn inspect_container(&self, id: &str) -> Result<ContainerDetail, DockerError> {
        self.docker.inspect_container(id).await
    }

    async fn container_logs(
        &self,
        id: &str,
        query: &LogsQuery,
    ) -> Result<Vec<LogLine>, DockerError> {
        self.docker.container_logs(id, query).await
    }

    async fn container_stats(&self, id: &str) -> Result<ContainerStats, DockerError> {
        self.docker.container_stats(id).await
    }

    async fn list_files(&self, id: &str, path: &str) -> Result<DirListing, DockerError> {
        self.docker.list_files(id, path).await
    }

    async fn read_file(&self, id: &str, path: &str) -> Result<FileContent, DockerError> {
        self.docker.read_file(id, path).await
    }

    async fn download_file(
        &self,
        id: &str,
        path: &str,
        directory: bool,
        out: &mut (dyn AsyncWrite + Unpin + Send),
    ) -> Result<(), DockerError> {
        self.docker.download_file(id, path, directory, out).await
    }

    async fn upload_file(&self, id: &str, dir: &str, file: Upload<'_>) -> Result<(), DockerError> {
        self.docker.upload_file(id, dir, file).await
    }

    async fn inspect_image(&self, reference: &str) -> Result<ImageDetail, DockerError> {
        self.docker.inspect_image(reference).await
    }

    async fn pull_image(
        &self,
        reference: &str,
        auth: Option<&RegistryAuth>,
    ) -> Result<PullResult, DockerError> {
        self.docker.pull_image(reference, auth).await
    }

    async fn check_registry_login(&self, auth: &RegistryAuth) -> Result<(), DockerError> {
        self.docker.check_registry_login(auth).await
    }

    async fn remove_image(
        &self,
        reference: &str,
        force: bool,
    ) -> Result<ImagesRemoved, DockerError> {
        self.docker.remove_image(reference, force).await
    }

    async fn prune_images(&self, all: bool) -> Result<ImagesRemoved, DockerError> {
        self.docker.prune_images(all).await
    }

    async fn list_volumes(&self) -> Result<Vec<VolumeSummary>, DockerError> {
        self.docker.list_volumes().await
    }

    async fn volume_usage(&self) -> Result<Vec<VolumeUsage>, DockerError> {
        self.docker.volume_usage().await
    }

    async fn inspect_volume(&self, name: &str) -> Result<VolumeDetail, DockerError> {
        self.docker.inspect_volume(name).await
    }

    async fn create_volume(&self, spec: &VolumeCreate) -> Result<VolumeDetail, DockerError> {
        self.docker.create_volume(spec).await
    }

    async fn remove_volume(&self, name: &str) -> Result<(), DockerError> {
        self.docker.remove_volume(name).await
    }

    async fn prune_volumes(&self, all: bool) -> Result<VolumesRemoved, DockerError> {
        self.docker.prune_volumes(all).await
    }

    async fn list_networks(&self) -> Result<Vec<NetworkSummary>, DockerError> {
        self.docker.list_networks().await
    }

    async fn inspect_network(&self, network: &str) -> Result<NetworkDetail, DockerError> {
        self.docker.inspect_network(network).await
    }

    async fn create_network(&self, spec: &NetworkCreate) -> Result<NetworkDetail, DockerError> {
        self.docker.create_network(spec).await
    }

    async fn remove_network(&self, network: &str) -> Result<(), DockerError> {
        self.docker.remove_network(network).await
    }

    async fn connect_network(
        &self,
        network: &str,
        spec: &NetworkConnect,
    ) -> Result<(), DockerError> {
        self.docker.connect_network(network, spec).await
    }

    async fn disconnect_network(
        &self,
        network: &str,
        container: &str,
        force: bool,
    ) -> Result<(), DockerError> {
        self.docker
            .disconnect_network(network, container, force)
            .await
    }

    async fn prune_networks(&self) -> Result<NetworksRemoved, DockerError> {
        self.docker.prune_networks().await
    }
}

/// What to do with the server's host key.
#[derive(Debug, Clone)]
pub enum HostKeyPolicy {
    /// Only this fingerprint (`SHA256:…`) is accepted.
    Expect(String),
    /// Accept an unknown key and report it (dev hosts only).
    TrustOnFirstUse,
    /// Refuse an unknown key with `SshError::HostKeyUnknown`, before any
    /// credential is sent, so the user can confirm it.
    RequireKnown,
}

/// Connect to a server described by `profile`.
pub async fn connect(
    profile: &ServerProfile,
    auth: SshAuth,
    host_key: HostKeyPolicy,
) -> Result<RemoteHost, RemoteError> {
    let started = Instant::now();
    let mut config = SshConfig::new(SshTarget::from(profile), auth);
    match host_key {
        HostKeyPolicy::Expect(fp) => config.expected_host_key = Some(fp),
        HostKeyPolicy::TrustOnFirstUse => {}
        HostKeyPolicy::RequireKnown => config.reject_unknown_host_key = true,
    }

    let session = Arc::new(SshSession::connect(&config).await?);
    let ssh_done = started.elapsed();

    let docker = pick_transport(&session, profile).await?;

    // The Compose version needs the Docker CLI (~50–100 ms to start), so it
    // must not delay the connection: look it up in the background.
    let compose_version = Arc::new(OnceLock::new());
    {
        let session = session.clone();
        let slot = compose_version.clone();
        tokio::spawn(async move {
            if let Ok(out) = session.exec("docker compose version --short").await
                && out.success()
            {
                let _ = slot.set(out.stdout_trimmed());
            }
        });
    }

    let total = started.elapsed();
    let timings = ConnectTimings {
        ssh: ssh_done,
        docker: total - ssh_done,
        total,
    };
    tracing::info!(
        server = %profile.id,
        transport = ?docker.connector().transport,
        ssh_ms = timings.ssh.as_millis() as u64,
        total_ms = timings.total.as_millis() as u64,
        "server connected"
    );

    Ok(RemoteHost {
        session,
        docker,
        compose_version,
        timings,
        cpu: Mutex::default(),
        docker_root: OnceCell::new(),
    })
}

async fn pick_transport(
    session: &Arc<SshSession>,
    profile: &ServerProfile,
) -> Result<HttpDocker<SshConnector>, RemoteError> {
    pick_transport_with_timeout(session, profile, Duration::from_secs(30)).await
}

pub(crate) async fn pick_transport_with_timeout(
    session: &Arc<SshSession>,
    profile: &ServerProfile,
    timeout: Duration,
) -> Result<HttpDocker<SshConnector>, RemoteError> {
    let try_one = |transport: DockerTransport| {
        let docker = HttpDocker::new(SshConnector {
            session: session.clone(),
            transport,
        })
        .with_timeout(timeout);
        async move { docker.ping().await.map(|()| docker) }
    };
    let socket = || DockerTransport::SocketForward {
        path: profile.docker_socket.clone(),
    };

    match profile.transport {
        TransportPreference::SocketForward => Ok(try_one(socket()).await?),
        TransportPreference::DialStdio => Ok(try_one(DockerTransport::DialStdio).await?),
        TransportPreference::Cli => Err(RemoteError::NotImplemented("Docker CLI transport")),
        TransportPreference::Auto => match try_one(socket()).await {
            Ok(docker) => Ok(docker),
            Err(socket_err) => {
                tracing::info!("socket forward failed ({socket_err}), trying dial-stdio");
                try_one(DockerTransport::DialStdio)
                    .await
                    .map_err(|dial_err| RemoteError::NoTransport {
                        socket: socket_err.to_string(),
                        dial: dial_err.to_string(),
                    })
            }
        },
    }
}

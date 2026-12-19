//! A connected server: one SSH session plus a Docker API client over it.
//!
//! [`connect`] opens the session, then picks how to reach the daemon:
//! 1. forward the Docker Unix socket (`direct-streamlocal`), or
//! 2. `docker system dial-stdio` (works with rootless Docker and contexts).
//!
//! The CLI fallback (`docker … --format json`, optionally with sudo) is not
//! implemented yet.

mod probe;

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use nem_core::{ActiveTransport, ContainerSummary, ServerInfo, ServerProfile, TransportPreference};
use nem_docker::{Connector, DockerApi, DockerError, HttpDocker};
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
            if let Ok(out) = session.exec("docker compose version --short").await {
                if out.success() {
                    let _ = slot.set(out.stdout_trimmed());
                }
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
    })
}

async fn pick_transport(
    session: &Arc<SshSession>,
    profile: &ServerProfile,
) -> Result<HttpDocker<SshConnector>, RemoteError> {
    let try_one = |transport: DockerTransport| {
        let docker = HttpDocker::new(SshConnector {
            session: session.clone(),
            transport,
        });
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

//! "Test connection" for the Add server form: run each step of a connection
//! and report what passed, so the user sees *where* it fails.
//!
//! TCP → host key → SSH login → Docker transport → Docker version → Compose.

use std::sync::Arc;
use std::time::{Duration, Instant};

use nem_core::ServerProfile;
use nem_docker::DockerApi;
use nem_ssh::{HostKeyInfo, SshAuth, SshConfig, SshError, SshSession, SshTarget};
use serde::Serialize;
use tokio::net::TcpStream;

use crate::pick_transport_with_timeout;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StepId {
    Tcp,
    HostKey,
    Auth,
    Docker,
    DockerVersion,
    Compose,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    Ok,
    /// Passed, but needs the user's attention (new host key, no Compose).
    Warn,
    Failed,
    /// Not run because an earlier step failed or needs confirmation.
    Skipped,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeStep {
    pub id: StepId,
    pub status: StepStatus,
    /// Technical detail (English): an address, a fingerprint, an error.
    pub detail: String,
    pub ms: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HostKeyStatus {
    /// Matches the fingerprint the user trusted.
    Trusted,
    /// Never seen: the user must compare and trust it.
    New,
    /// Differs from the trusted one: possible man-in-the-middle.
    Changed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeReport {
    pub steps: Vec<ProbeStep>,
    pub host_key: Option<HostKeyInfo>,
    pub host_key_status: Option<HostKeyStatus>,
    /// Every step passed (warnings allowed).
    pub ok: bool,
}

struct Steps(Vec<ProbeStep>);

impl Steps {
    fn push(&mut self, id: StepId, status: StepStatus, detail: impl Into<String>, ms: Option<u32>) {
        self.0.push(ProbeStep {
            id,
            status,
            detail: detail.into(),
            ms,
        });
    }

    /// Mark every step not reported yet as skipped.
    fn finish(
        mut self,
        host_key: Option<HostKeyInfo>,
        status: Option<HostKeyStatus>,
    ) -> ProbeReport {
        use StepId::*;
        for id in [Tcp, HostKey, Auth, Docker, DockerVersion, Compose] {
            if !self.0.iter().any(|s| s.id == id) {
                self.push(id, StepStatus::Skipped, "", None);
            }
        }
        let ok = self
            .0
            .iter()
            .all(|s| matches!(s.status, StepStatus::Ok | StepStatus::Warn));
        ProbeReport {
            steps: self.0,
            host_key,
            host_key_status: status,
            ok,
        }
    }
}

fn ms(d: Duration) -> Option<u32> {
    Some(d.as_millis().min(u32::MAX as u128) as u32)
}

/// Test a connection without keeping it.
///
/// `trusted_host_key` is the fingerprint the user already trusts for this
/// server, if any. With password login and no trusted key, the probe stops
/// after the key exchange: the password is only sent once the user has
/// confirmed the host key.
pub async fn probe(
    profile: &ServerProfile,
    auth: SshAuth,
    trusted_host_key: Option<String>,
) -> ProbeReport {
    let mut steps = Steps(Vec::new());
    let target = SshTarget::from(profile);

    if target.proxy_jump.is_some() {
        steps.push(
            StepId::Tcp,
            StepStatus::Failed,
            "ProxyJump is not supported yet",
            None,
        );
        return steps.finish(None, None);
    }

    // 1. TCP
    let addr = format!("{}:{}", target.host, target.port);
    let started = Instant::now();
    match tokio::time::timeout(
        Duration::from_secs(5),
        TcpStream::connect((target.host.as_str(), target.port)),
    )
    .await
    {
        Ok(Ok(_)) => steps.push(StepId::Tcp, StepStatus::Ok, &addr, ms(started.elapsed())),
        Ok(Err(e)) => {
            steps.push(
                StepId::Tcp,
                StepStatus::Failed,
                format!("{addr}: {}", nem_ssh::format_connect_io_error(&e)),
                None,
            );
            return steps.finish(None, None);
        }
        Err(_) => {
            steps.push(
                StepId::Tcp,
                StepStatus::Failed,
                format!("{addr}: timed out"),
                None,
            );
            return steps.finish(None, None);
        }
    }

    // 2–3. Host key + login
    let is_password = matches!(auth, SshAuth::Password(_));
    let key_perm_warn = match &auth {
        SshAuth::KeyFile { path, .. } => nem_ssh::key_permission_warning(path),
        _ => None,
    };
    let mut config = SshConfig::new(target.clone(), auth);
    config.reject_unknown_host_key = is_password && trusted_host_key.is_none();
    config.expected_host_key = trusted_host_key.clone();

    let started = Instant::now();
    let (result, seen) = SshSession::connect_reporting(&config).await;
    let key_status = seen.as_ref().map(|k| match &trusted_host_key {
        Some(t) if *t == k.fingerprint => HostKeyStatus::Trusted,
        Some(_) => HostKeyStatus::Changed,
        None => HostKeyStatus::New,
    });
    if let (Some(k), Some(st)) = (&seen, key_status) {
        let status = match st {
            HostKeyStatus::Trusted => StepStatus::Ok,
            HostKeyStatus::New => StepStatus::Warn,
            HostKeyStatus::Changed => StepStatus::Failed,
        };
        steps.push(
            StepId::HostKey,
            status,
            format!("{} {}", k.algorithm, k.fingerprint),
            None,
        );
    }

    let session = match result {
        Ok(session) => {
            let (status, detail) = match key_perm_warn {
                Some(w) => (
                    StepStatus::Warn,
                    format!("{}@{} ({w})", target.user, target.host),
                ),
                None => (StepStatus::Ok, format!("{}@{}", target.user, target.host)),
            };
            steps.push(StepId::Auth, status, detail, ms(started.elapsed()));
            Arc::new(session)
        }
        Err(e) => {
            match e {
                // Already reported by the host key step.
                SshError::HostKeyChanged { .. } | SshError::HostKeyUnknown { .. } => {}
                other if seen.is_none() => {
                    steps.push(StepId::HostKey, StepStatus::Failed, other.to_string(), None);
                }
                other => steps.push(StepId::Auth, StepStatus::Failed, other.to_string(), None),
            }
            return steps.finish(seen, key_status);
        }
    };

    // 4. Docker transport
    let docker = match pick_transport_with_timeout(&session, profile, Duration::from_secs(8)).await
    {
        Ok(docker) => {
            let detail = match docker.connector().transport() {
                crate::DockerTransport::SocketForward { path } => format!("socket forward {path}"),
                crate::DockerTransport::DialStdio => "docker system dial-stdio".to_owned(),
            };
            steps.push(StepId::Docker, StepStatus::Ok, detail, None);
            docker
        }
        Err(e) => {
            steps.push(StepId::Docker, StepStatus::Failed, e.to_string(), None);
            session.disconnect().await;
            return steps.finish(seen, key_status);
        }
    };

    // 5. Docker version
    match docker.server_info().await {
        Ok(info) => steps.push(
            StepId::DockerVersion,
            StepStatus::Ok,
            format!(
                "Docker {} · API {} · {}",
                info.docker_version, info.api_version, info.os
            ),
            None,
        ),
        Err(e) => steps.push(
            StepId::DockerVersion,
            StepStatus::Failed,
            e.to_string(),
            None,
        ),
    }

    // 6. Compose (optional: its absence is only a warning)
    match tokio::time::timeout(
        Duration::from_secs(5),
        session.exec("docker compose version --short"),
    )
    .await
    {
        Ok(Ok(out)) if out.success() => {
            steps.push(StepId::Compose, StepStatus::Ok, out.stdout_trimmed(), None)
        }
        Ok(Ok(_)) => steps.push(
            StepId::Compose,
            StepStatus::Warn,
            "docker compose not found",
            None,
        ),
        Ok(Err(e)) => steps.push(StepId::Compose, StepStatus::Warn, e.to_string(), None),
        Err(_) => steps.push(
            StepId::Compose,
            StepStatus::Warn,
            "docker compose timed out",
            None,
        ),
    }

    session.disconnect().await;
    steps.finish(seen, key_status)
}

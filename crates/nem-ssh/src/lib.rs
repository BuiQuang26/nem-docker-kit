//! SSH layer for NEM Docker Kit, built on `russh`.
//!
//! One [`SshSession`] per server carries many channels: the Docker API
//! (forwarded Unix socket or `docker system dial-stdio`), one-shot commands,
//! interactive shells on a PTY, forwarded ports, and later SFTP.
//!
//! Not done yet: ProxyJump. Host keys are stored, and dropped sessions opened
//! again, by the desktop app.

mod auth;
mod session;
mod shell;
mod ssh_config;
mod tunnel;

use std::path::PathBuf;
use std::time::Duration;

use nem_core::ServerProfile;
use serde::{Deserialize, Serialize};
pub use zeroize::Zeroizing;

pub use auth::{AgentKey, key_permission_warning, list_agent_keys};
pub use session::{ExecOutput, SshSession, SshStream};
pub use shell::{PtySize, ShellEvent, ShellReader, ShellWriter};
pub use ssh_config::{SshConfigHost, parse_ssh_config, read_user_ssh_config};
pub use tunnel::{Tunnel, TunnelEnd, reset};

/// Where to open an SSH session, derived from a [`ServerProfile`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshTarget {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub proxy_jump: Option<String>,
}

impl From<&ServerProfile> for SshTarget {
    fn from(p: &ServerProfile) -> Self {
        Self {
            host: p.host.clone(),
            port: p.port,
            user: p.user.clone(),
            proxy_jump: p.proxy_jump.clone(),
        }
    }
}

/// Credentials for one connection attempt. Secrets come from the keychain
/// and are only held for the duration of the handshake.
#[derive(Clone)]
pub enum SshAuth {
    /// ssh-agent: `SSH_AUTH_SOCK` on macOS/Linux, OpenSSH agent pipe or
    /// Pageant on Windows. With a fingerprint, only that key is offered.
    Agent {
        fingerprint: Option<String>,
    },
    KeyFile {
        path: PathBuf,
        passphrase: Option<Zeroizing<String>>,
    },
    Password(Zeroizing<String>),
}

impl SshAuth {
    pub fn password(secret: impl Into<String>) -> Self {
        Self::Password(Zeroizing::new(secret.into()))
    }

    pub fn key_file(path: impl Into<PathBuf>, passphrase: Option<String>) -> Self {
        Self::KeyFile {
            path: path.into(),
            passphrase: passphrase.map(Zeroizing::new),
        }
    }
}

impl std::fmt::Debug for SshAuth {
    // Never print secrets.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Agent { fingerprint } => f
                .debug_struct("Agent")
                .field("fingerprint", fingerprint)
                .finish(),
            Self::KeyFile { path, .. } => f.debug_struct("KeyFile").field("path", path).finish(),
            Self::Password(_) => f.write_str("Password(***)"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SshConfig {
    pub target: SshTarget,
    pub auth: SshAuth,
    /// SHA256 fingerprint we trust for this host (`SHA256:…`), if known.
    /// `None` = first connection: accept and report it (trust on first use).
    pub expected_host_key: Option<String>,
    /// With no `expected_host_key`, refuse the host key instead of trusting
    /// it, so the user can confirm it before any credential is sent.
    pub reject_unknown_host_key: bool,
    pub connect_timeout: Duration,
    pub keepalive_interval: Duration,
}

impl SshConfig {
    pub fn new(target: SshTarget, auth: SshAuth) -> Self {
        Self {
            target,
            auth,
            expected_host_key: None,
            reject_unknown_host_key: false,
            connect_timeout: Duration::from_secs(10),
            keepalive_interval: Duration::from_secs(15),
        }
    }
}

/// The server's host key, as seen during the handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostKeyInfo {
    pub algorithm: String,
    /// `SHA256:…`, as printed by `ssh-keygen -lf`.
    pub fingerprint: String,
}

/// Outcome of checking a server's host key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum HostKeyCheck {
    /// Key matches the stored one.
    Trusted,
    /// First connection: the caller should store this fingerprint
    /// (and, in the UI, ask the user to confirm it).
    Unknown { fingerprint: String },
}

#[derive(Debug, thiserror::Error)]
pub enum SshError {
    #[error("cannot reach {host}:{port}: {reason}")]
    Unreachable {
        host: String,
        port: u16,
        reason: String,
    },
    #[error("timed out connecting to {host}:{port}")]
    Timeout { host: String, port: u16 },
    #[error("authentication failed for {user}: {reason}")]
    AuthFailed { user: String, reason: String },
    #[error("host key for {host} has changed (expected {expected}, got {got})")]
    HostKeyChanged {
        host: String,
        expected: String,
        got: String,
    },
    #[error("unknown host key for {host} ({fingerprint}): confirm it first")]
    HostKeyUnknown { host: String, fingerprint: String },
    #[error("cannot open channel: {0}")]
    Channel(String),
    /// `AllowTcpForwarding no` or `PermitOpen` in the server's sshd_config.
    #[error("the SSH server does not allow forwarding to {0}")]
    ForwardDenied(String),
    #[error("the server cannot reach {0}")]
    ForwardTarget(String),
    #[error("SSH protocol error: {0}")]
    Protocol(String),
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
}

impl From<russh::Error> for SshError {
    fn from(e: russh::Error) -> Self {
        Self::Protocol(e.to_string())
    }
}

/// Formats a TCP connect I/O error, adding a macOS Local Network privacy hint
/// when macOS blocks a LAN connection with `EHOSTUNREACH` (os error 65).
pub fn format_connect_io_error(err: &std::io::Error) -> String {
    #[cfg(target_os = "macos")]
    if err.raw_os_error() == Some(65) {
        return format!(
            "{err} — on macOS, allow Local Network access in System Settings > Privacy & Security > Local Network"
        );
    }
    err.to_string()
}

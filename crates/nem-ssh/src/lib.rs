//! SSH layer for NEM Docker Kit.
//!
//! Planned (phase 0 spike, built on `russh`):
//! - one long-lived session per server, many channels on it
//!   (Docker API, logs, stats, exec, SFTP);
//! - auth by ssh-agent (Unix socket / Windows OpenSSH pipe / Pageant),
//!   key file or password, with secrets from `nem-secrets`;
//! - host key verification against the app's own known_hosts (TOFU);
//! - keepalive and reconnect with exponential backoff;
//! - `direct-streamlocal` forwarding to the Docker socket, and
//!   `docker system dial-stdio` as an exec fallback.
//!
//! Today this crate only holds the types the rest of the app depends on.

use nem_core::ServerProfile;
use serde::{Deserialize, Serialize};

/// Where and how to open an SSH session, derived from a [`ServerProfile`].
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

/// Outcome of checking a server's host key against known_hosts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum HostKeyCheck {
    /// Key matches the stored one.
    Trusted,
    /// First connection: the user must confirm this fingerprint.
    Unknown { fingerprint: String },
    /// Key differs from the stored one: possible MITM, refuse by default.
    Changed { expected: String, got: String },
}

#[derive(Debug, thiserror::Error)]
pub enum SshError {
    #[error("cannot reach {host}:{port}: {reason}")]
    Unreachable {
        host: String,
        port: u16,
        reason: String,
    },
    #[error("authentication failed for {user}")]
    AuthFailed { user: String },
    #[error("host key for {host} has changed")]
    HostKeyChanged { host: String },
    #[error("not implemented yet: {0}")]
    NotImplemented(&'static str),
}

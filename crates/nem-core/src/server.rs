use serde::{Deserialize, Serialize};

/// Stable identifier of a saved server profile.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ServerId(pub String);

impl ServerId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ServerId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A saved SSH connection to one Docker host.
///
/// Secrets (passwords, key passphrases) are never stored here: they live in
/// the OS keychain, keyed by the profile id (see `nem-secrets`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerProfile {
    pub id: ServerId,
    pub name: String,
    /// Sidebar group, e.g. "Production".
    pub group: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: AuthMethod,
    /// OpenSSH-style `user@host:port` of a bastion, if any.
    pub proxy_jump: Option<String>,
    pub transport: TransportPreference,
    pub docker_socket: String,
    /// Production hosts get stronger confirmations for destructive actions.
    pub production: bool,
    /// Allow `sudo docker …` for the CLI fallback.
    pub allow_sudo: bool,
}

impl ServerProfile {
    pub const DEFAULT_DOCKER_SOCKET: &'static str = "/var/run/docker.sock";

    /// `user@host:port`, as shown under the server name.
    pub fn address(&self) -> String {
        format!("{}@{}:{}", self.user, self.host, self.port)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AuthMethod {
    /// ssh-agent (macOS/Linux socket, Windows OpenSSH agent pipe or Pageant).
    Agent { fingerprint: Option<String> },
    /// Private key file; the passphrase, if any, is in the keychain.
    KeyFile { path: String },
    /// Password, stored in the keychain.
    Password,
}

/// How the app should reach the Docker Engine API through SSH.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TransportPreference {
    /// Try socket forward, then `docker system dial-stdio`, then the CLI.
    #[default]
    Auto,
    SocketForward,
    DialStdio,
    Cli,
}

/// The transport actually in use once connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActiveTransport {
    SocketForward,
    DialStdio,
    Cli,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected {
        latency_ms: u32,
        transport: ActiveTransport,
    },
    Reconnecting {
        attempt: u32,
    },
    Failed {
        message: String,
    },
}

/// What `GET /version` and `GET /info` tell us about the host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    pub docker_version: String,
    pub api_version: String,
    pub os: String,
    pub compose_version: Option<String>,
    pub containers_total: u32,
    pub containers_running: u32,
    pub images: u32,
    /// CPUs and memory the daemon sees (`NCPU`, `MemTotal` of `/info`).
    pub ncpu: u32,
    pub mem_total: u64,
    /// Where Docker keeps its data, e.g. `/var/lib/docker`.
    pub docker_root_dir: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_state_serializes_with_tag_and_camel_case_fields() {
        let s = ConnectionState::Connected {
            latency_ms: 23,
            transport: ActiveTransport::SocketForward,
        };
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"state": "connected", "latencyMs": 23, "transport": "socketForward"})
        );
    }

    #[test]
    fn auth_method_round_trips() {
        let a = AuthMethod::KeyFile {
            path: "~/.ssh/id_ed25519".into(),
        };
        let json = serde_json::to_string(&a).unwrap();
        assert_eq!(json, r#"{"kind":"keyFile","path":"~/.ssh/id_ed25519"}"#);
        assert_eq!(serde_json::from_str::<AuthMethod>(&json).unwrap(), a);
    }
}

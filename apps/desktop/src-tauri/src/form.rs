//! The Add / Edit server form: input payload, validation, id generation.

use nem_core::{AuthMethod, ServerId, ServerProfile, TransportPreference};
use nem_secrets::SecretString;
use serde::{Deserialize, Deserializer};

use crate::error::CommandError;

fn deserialize_opt_secret<'de, D>(deserializer: D) -> Result<Option<SecretString>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.map(SecretString::new))
}

/// What the form sends. Secrets travel only in `secret`, never in the
/// profile, and are written to the keychain (or kept for this session).
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInput {
    /// Set when editing an existing server.
    pub id: Option<ServerId>,
    pub name: String,
    pub group: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: AuthMethod,
    pub proxy_jump: Option<String>,
    pub transport: TransportPreference,
    pub docker_socket: String,
    pub production: bool,
    pub allow_sudo: bool,
    /// Password or key passphrase just typed. `None`: keep / use the saved one.
    #[serde(default, deserialize_with = "deserialize_opt_secret")]
    pub secret: Option<SecretString>,
    /// Store `secret` in the OS keychain (otherwise only for this session).
    pub save_secret: bool,
    /// Explicitly remove any stored secret (e.g. switching to an unencrypted key file).
    #[serde(default)]
    pub clear_secret: bool,
    /// Fingerprint the user confirmed with "Trust host key".
    pub trusted_host_key: Option<String>,
}

impl std::fmt::Debug for ServerInput {
    // Never print plaintext secrets in logs or panic messages.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerInput")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("group", &self.group)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("auth", &self.auth)
            .field("proxy_jump", &self.proxy_jump)
            .field("transport", &self.transport)
            .field("docker_socket", &self.docker_socket)
            .field("production", &self.production)
            .field("allow_sudo", &self.allow_sudo)
            .field("secret", &self.secret.as_ref().map(|_| "***"))
            .field("save_secret", &self.save_secret)
            .field("clear_secret", &self.clear_secret)
            .field("trusted_host_key", &self.trusted_host_key)
            .finish()
    }
}

fn trimmed(s: &str) -> String {
    s.trim().to_owned()
}

fn non_empty(s: &Option<String>) -> Option<String> {
    s.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

impl ServerInput {
    /// Validate and build the profile (with a placeholder id when new).
    pub fn to_profile(&self) -> Result<ServerProfile, CommandError> {
        let name = trimmed(&self.name);
        if name.is_empty() {
            return Err(CommandError::invalid("name", "name is required"));
        }
        let host = trimmed(&self.host);
        if host.is_empty() {
            return Err(CommandError::invalid("host", "host is required"));
        }
        if host.contains(char::is_whitespace) || host.contains('@') {
            return Err(CommandError::invalid(
                "host",
                "host must be a name or an IP address, without user@",
            ));
        }
        if self.port == 0 {
            return Err(CommandError::invalid("port", "port must be 1–65535"));
        }
        let user = trimmed(&self.user);
        if user.is_empty() {
            return Err(CommandError::invalid("user", "user is required"));
        }
        let auth = match &self.auth {
            AuthMethod::KeyFile { path } => {
                let path = trimmed(path);
                if path.is_empty() {
                    return Err(CommandError::invalid(
                        "keyPath",
                        "private key path is required",
                    ));
                }
                AuthMethod::KeyFile { path }
            }
            AuthMethod::Agent { fingerprint } => AuthMethod::Agent {
                fingerprint: non_empty(fingerprint),
            },
            AuthMethod::Password => AuthMethod::Password,
        };
        let docker_socket = match trimmed(&self.docker_socket) {
            s if s.is_empty() => ServerProfile::DEFAULT_DOCKER_SOCKET.to_owned(),
            s if s.starts_with('/') => s,
            _ => {
                return Err(CommandError::invalid(
                    "dockerSocket",
                    "socket path must be absolute",
                ));
            }
        };
        let group = match trimmed(&self.group) {
            g if g.is_empty() => "Servers".to_owned(),
            g => g,
        };

        Ok(ServerProfile {
            id: self.id.clone().unwrap_or_else(|| ServerId::new("")),
            name,
            group,
            host,
            port: self.port,
            user,
            auth,
            proxy_jump: non_empty(&self.proxy_jump),
            transport: self.transport,
            docker_socket,
            production: self.production,
            allow_sudo: self.allow_sudo,
        })
    }
}

/// A readable, unique id from the display name: `Prod API 01` → `prod-api-01`.
pub fn new_id(name: &str, taken: impl Fn(&str) -> bool) -> ServerId {
    use unicode_normalization::UnicodeNormalization;
    // Drop accents (NFD + skip combining marks) so "Máy chủ" → "may-chu".
    let folded: String = name
        .to_lowercase()
        .replace('đ', "d")
        .nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .collect();
    let mut slug = String::new();
    for c in folded.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    let base = if slug.is_empty() { "server" } else { slug };
    if !taken(base) {
        return ServerId::new(base);
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|id| !taken(id))
        .map(ServerId::new)
        .expect("unbounded range")
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn input() -> ServerInput {
        ServerInput {
            id: None,
            name: " Prod API 01 ".into(),
            group: "".into(),
            host: " 10.0.1.12 ".into(),
            port: 22,
            user: "deploy".into(),
            auth: AuthMethod::Agent {
                fingerprint: Some(" ".into()),
            },
            proxy_jump: Some("".into()),
            transport: TransportPreference::Auto,
            docker_socket: "".into(),
            production: true,
            allow_sudo: false,
            secret: None,
            save_secret: false,
            clear_secret: false,
            trusted_host_key: None,
        }
    }

    #[test]
    fn debug_redacts_secret() {
        let mut i = input();
        i.secret = Some(SecretString::new("super-secret-password".into()));
        let rendered = format!("{i:?}");
        assert!(!rendered.contains("super-secret-password"));
        assert!(rendered.contains("***"));
    }

    #[test]
    fn normalizes_input() {
        let p = input().to_profile().unwrap();
        assert_eq!(p.name, "Prod API 01");
        assert_eq!(p.host, "10.0.1.12");
        assert_eq!(p.group, "Servers");
        assert_eq!(p.docker_socket, "/var/run/docker.sock");
        assert_eq!(p.proxy_jump, None);
        assert_eq!(p.auth, AuthMethod::Agent { fingerprint: None });
    }

    #[test]
    fn rejects_bad_fields() {
        let field = |f: fn(&mut ServerInput)| {
            let mut i = input();
            f(&mut i);
            i.to_profile().unwrap_err().field
        };
        assert_eq!(field(|i| i.name = " ".into()), Some("name"));
        assert_eq!(field(|i| i.host = "root@x".into()), Some("host"));
        assert_eq!(field(|i| i.port = 0), Some("port"));
        assert_eq!(field(|i| i.user = "".into()), Some("user"));
        assert_eq!(
            field(|i| i.auth = AuthMethod::KeyFile { path: "".into() }),
            Some("keyPath")
        );
        assert_eq!(
            field(|i| i.docker_socket = "x.sock".into()),
            Some("dockerSocket")
        );
    }

    #[test]
    fn ids_are_slugs_and_unique() {
        assert_eq!(new_id("Prod API #1", |_| false).as_str(), "prod-api-1");
        assert_eq!(
            new_id("Máy chủ Đà Nẵng", |_| false).as_str(),
            "may-chu-da-nang"
        );
        assert_eq!(new_id("!!!", |_| false).as_str(), "server");
        let taken = |id: &str| id == "web" || id == "web-2";
        assert_eq!(new_id("web", taken).as_str(), "web-3");
    }
}

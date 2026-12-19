use std::path::{Path, PathBuf};
use std::sync::Arc;

use russh::client::{Handle, Handler};
use russh::keys::{PrivateKeyWithHashAlg, load_secret_key};

use crate::{SshAuth, SshError};

pub(crate) async fn authenticate<H: Handler>(
    handle: &mut Handle<H>,
    user: &str,
    auth: &SshAuth,
) -> Result<(), SshError> {
    let failed = |reason: String| SshError::AuthFailed {
        user: user.to_owned(),
        reason,
    };

    match auth {
        SshAuth::Password(password) => {
            let res = handle
                .authenticate_password(user, password.as_str())
                .await
                .map_err(|e| failed(e.to_string()))?;
            if res.success() {
                Ok(())
            } else {
                Err(failed("password rejected".into()))
            }
        }
        SshAuth::KeyFile { path, passphrase } => {
            let path = expand_home(path);
            if let Some(warning) = key_permission_warning(&path) {
                tracing::warn!(path = %path.display(), "{warning}");
            }
            let key = load_secret_key(&path, passphrase.as_deref().map(String::as_str))
                .map_err(|e| failed(format!("cannot load {}: {e}", path.display())))?;
            let hash_alg = handle
                .best_supported_rsa_hash()
                .await
                .map_err(|e| failed(e.to_string()))?
                .flatten();
            let res = handle
                .authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg))
                .await
                .map_err(|e| failed(e.to_string()))?;
            if res.success() {
                Ok(())
            } else {
                Err(failed(format!("key {} rejected", path.display())))
            }
        }
        SshAuth::Agent { fingerprint } => agent::authenticate(handle, user, fingerprint.as_deref())
            .await
            .map_err(failed),
    }
}

/// Returns a human-readable warning when an SSH private key file has
/// group- or world-accessible permissions on Unix (e.g. `0644` instead of `0600`).
pub fn key_permission_warning(path: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let expanded = expand_home(path);
        let meta = std::fs::metadata(&expanded).ok()?;
        if !meta.is_file() {
            return None;
        }
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Some(format!(
                "key permissions {:04o} are too open; run chmod 600",
                mode
            ));
        }
        None
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// `~/x` → `$HOME/x` (also `%USERPROFILE%` on Windows).
pub(crate) fn expand_home(path: &Path) -> PathBuf {
    let Ok(rest) = path.strip_prefix("~") else {
        return path.to_owned();
    };
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    match home {
        Some(home) => PathBuf::from(home).join(rest),
        None => path.to_owned(),
    }
}

/// A key held by the running ssh-agent.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentKey {
    pub algorithm: String,
    /// `SHA256:…`
    pub fingerprint: String,
    pub comment: String,
}

/// Keys offered by the local ssh-agent (or Pageant / the Windows OpenSSH
/// agent). Fails with a readable reason when no agent is running.
pub async fn list_agent_keys() -> Result<Vec<AgentKey>, String> {
    agent::with_agent(|mut agent| async move {
        let ids = agent
            .request_identities()
            .await
            .map_err(|e| format!("cannot list agent keys: {e}"))?;
        Ok(ids
            .iter()
            .map(|id| {
                let key = id.public_key();
                AgentKey {
                    algorithm: key.algorithm().to_string(),
                    fingerprint: key.fingerprint(russh::keys::HashAlg::Sha256).to_string(),
                    comment: id.comment().to_owned(),
                }
            })
            .collect())
    })
    .await
}

mod agent {
    use std::future::Future;

    use russh::client::{Handle, Handler};
    use russh::keys::HashAlg;
    use russh::keys::agent::client::{AgentClient, AgentStream};
    use tokio::io::{AsyncRead, AsyncWrite};

    /// The agent's stream type differs per platform; boxing hides it.
    pub(super) type DynAgent = AgentClient<Box<dyn AgentStream + Send + Unpin + 'static>>;

    /// Connect to the platform's agent and run `f` with it.
    pub(super) async fn with_agent<T, F, Fut>(f: F) -> Result<T, String>
    where
        F: FnOnce(DynAgent) -> Fut,
        Fut: Future<Output = Result<T, String>>,
    {
        #[cfg(unix)]
        {
            let agent = AgentClient::connect_env()
                .await
                .map_err(|e| format!("ssh-agent unavailable ({e}); is SSH_AUTH_SOCK set?"))?;
            f(agent.dynamic()).await
        }
        #[cfg(windows)]
        {
            const OPENSSH_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";
            match AgentClient::connect_named_pipe(OPENSSH_PIPE).await {
                Ok(agent) => f(agent.dynamic()).await,
                Err(_) => {
                    let agent = AgentClient::connect_pageant()
                        .await
                        .map_err(|e| format!("no OpenSSH agent or Pageant running ({e})"))?;
                    f(agent.dynamic()).await
                }
            }
        }
    }

    /// Try the agent's keys (or only the one with `only`'s fingerprint)
    /// until the server accepts one.
    pub(super) async fn authenticate<H: Handler>(
        handle: &mut Handle<H>,
        user: &str,
        only: Option<&str>,
    ) -> Result<(), String> {
        with_agent(|agent| try_identities(handle, user, agent, only)).await
    }

    async fn try_identities<H, S>(
        handle: &mut Handle<H>,
        user: &str,
        mut agent: AgentClient<S>,
        only: Option<&str>,
    ) -> Result<(), String>
    where
        H: Handler,
        S: AsyncRead + AsyncWrite + Unpin + Send,
    {
        let mut identities = agent
            .request_identities()
            .await
            .map_err(|e| format!("cannot list agent keys: {e}"))?;
        if identities.is_empty() {
            return Err("ssh-agent has no keys (try ssh-add)".into());
        }
        if let Some(fp) = only {
            identities.retain(|id| id.public_key().fingerprint(HashAlg::Sha256).to_string() == fp);
            if identities.is_empty() {
                return Err(format!("key {fp} is no longer in ssh-agent"));
            }
        }
        let hash_alg = handle
            .best_supported_rsa_hash()
            .await
            .map_err(|e| e.to_string())?
            .flatten();

        for identity in &identities {
            let key = identity.public_key().into_owned();
            match handle
                .authenticate_publickey_with(user, key, hash_alg, &mut agent)
                .await
            {
                Ok(res) if res.success() => return Ok(()),
                Ok(_) => continue,
                Err(e) => tracing::debug!("agent key refused to sign: {e}"),
            }
        }
        Err(format!(
            "none of the {} agent keys was accepted",
            identities.len()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_tilde_only_at_start() {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        if let Some(home) = home {
            assert_eq!(
                expand_home(Path::new("~/.ssh/id_ed25519")),
                PathBuf::from(home).join(".ssh/id_ed25519")
            );
        }
        assert_eq!(expand_home(Path::new("/a/~b")), PathBuf::from("/a/~b"));
    }

    #[cfg(unix)]
    #[test]
    fn detects_overly_open_key_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("nem-ssh-perm-test-{}", std::process::id()));
        std::fs::write(&path, "dummy").unwrap();

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let warn = key_permission_warning(&path).expect("0644 should warn");
        assert!(warn.contains("0644"));

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(key_permission_warning(&path), None);

        let _ = std::fs::remove_file(&path);
    }
}

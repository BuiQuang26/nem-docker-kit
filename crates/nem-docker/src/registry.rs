//! Credentials for image registries, as the Engine API wants them.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE;
use serde_json::json;
use zeroize::Zeroizing;

/// A login sent along with a pull. The daemon uses it once and does not
/// store it.
#[derive(Clone)]
pub struct RegistryAuth {
    pub registry: String,
    pub username: String,
    pub password: Zeroizing<String>,
}

impl std::fmt::Debug for RegistryAuth {
    // Never print the password.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegistryAuth")
            .field("registry", &self.registry)
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

impl RegistryAuth {
    /// Body of `POST /auth`.
    pub(crate) fn json(&self) -> Zeroizing<String> {
        let address = if self.registry == nem_core::DOCKER_HUB {
            "https://index.docker.io/v1/"
        } else {
            &self.registry
        };
        Zeroizing::new(
            json!({
                "username": self.username,
                "password": self.password.as_str(),
                "serveraddress": address,
            })
            .to_string(),
        )
    }

    /// Value of the `X-Registry-Auth` header.
    pub(crate) fn header(&self) -> Zeroizing<String> {
        Zeroizing::new(URL_SAFE.encode(self.json().as_bytes()))
    }
}

/// Whether a failed pull says the registry wants a (different) login.
/// Registries also answer this for repositories that do not exist, so as not
/// to tell which ones are there.
pub(crate) fn wants_login(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    [
        "unauthorized",
        "authentication required",
        "docker login",
        "no basic auth credentials",
        "access denied",
        "denied: ",
        "403 forbidden",
    ]
    .iter()
    .any(|s| m.contains(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_is_url_safe_json_and_debug_hides_the_password() {
        let auth = RegistryAuth {
            registry: "docker.io".into(),
            username: "me".into(),
            password: Zeroizing::new("p?ss>\"ÿ".into()),
        };
        let raw = URL_SAFE.decode(auth.header().as_bytes()).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(v["username"], "me");
        assert_eq!(v["password"], "p?ss>\"ÿ");
        assert_eq!(v["serveraddress"], "https://index.docker.io/v1/");
        assert!(!format!("{auth:?}").contains("p?ss"));
    }

    #[test]
    fn login_errors() {
        for yes in [
            "pull access denied for x/y, repository does not exist or may require 'docker login'",
            "Head \"https://ghcr.io/v2/x/manifests/1\": denied: denied",
            "unauthorized: authentication required",
            "no basic auth credentials",
        ] {
            assert!(wants_login(yes), "{yes}");
        }
        for no in [
            "manifest for nginx:nope not found: manifest unknown",
            "toomanyrequests: rate limit",
            "dial tcp: lookup x.io: no such host",
        ] {
            assert!(!wants_login(no), "{no}");
        }
    }
}

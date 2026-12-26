//! Image registries and who the user is logged in as on them.

use serde::{Deserialize, Serialize};

/// The registry of references that name none.
pub const DOCKER_HUB: &str = "docker.io";

/// A login a server's pulls use. The password is never part of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryLogin {
    /// `host[:port]`, see [`normalize_registry`].
    pub registry: String,
    pub username: String,
    /// Kept in the OS keychain; otherwise only until the app quits.
    pub saved: bool,
}

/// The registry an image reference is pulled from: `nginx` → `docker.io`,
/// `ghcr.io/org/app:1` → `ghcr.io`. Same rule as the Docker daemon, so a
/// password never goes to a registry other than the one it is for.
pub fn registry_of(reference: &str) -> String {
    match reference.split_once('/') {
        Some((first, _))
            if first.contains(['.', ':'])
                || first == "localhost"
                || first.bytes().any(|b| b.is_ascii_uppercase()) =>
        {
            canonical(first)
        }
        _ => DOCKER_HUB.to_owned(),
    }
}

fn canonical(host: &str) -> String {
    let host = host.to_ascii_lowercase();
    match host.as_str() {
        "index.docker.io" | "registry-1.docker.io" | "hub.docker.com" => DOCKER_HUB.to_owned(),
        _ => host,
    }
}

/// What the user typed (`https://GHCR.io/`) as `host[:port]`, or `None` when
/// it cannot be the registry of any image.
pub fn normalize_registry(input: &str) -> Option<String> {
    let s = input.trim();
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(s);
    // Docker Hub's own name for itself is a URL with a path.
    let s = s.strip_suffix("/v1/").unwrap_or(s).trim_end_matches('/');
    let (host, port) = match s.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (s, None),
    };
    let host_ok = !host.is_empty()
        && host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-'])
        && !host.contains("..");
    let port_ok = port.is_none_or(|p| p.parse::<u16>().is_ok_and(|n| n > 0));
    // `myregistry/app` means Docker Hub's user `myregistry`.
    let names_a_registry = host.contains('.') || port.is_some() || host == "localhost";
    (host_ok && port_ok && names_a_registry).then(|| canonical(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registries_of_references() {
        for (reference, registry) in [
            ("nginx", "docker.io"),
            ("nginx:1.27", "docker.io"),
            ("org/app:1", "docker.io"),
            ("docker.io/org/app", "docker.io"),
            ("index.docker.io/org/app", "docker.io"),
            ("ghcr.io/org/app:1", "ghcr.io"),
            ("GHCR.io/org/app", "ghcr.io"),
            ("localhost/app", "localhost"),
            ("localhost:5000/app@sha256:ab", "localhost:5000"),
            ("reg.example.com:8443/a/b", "reg.example.com:8443"),
        ] {
            assert_eq!(registry_of(reference), registry, "{reference}");
        }
    }

    #[test]
    fn typed_registries() {
        for (typed, registry) in [
            (" https://GHCR.io/ ", "ghcr.io"),
            ("https://index.docker.io/v1/", "docker.io"),
            ("hub.docker.com", "docker.io"),
            ("localhost", "localhost"),
            ("nas:5000", "nas:5000"),
        ] {
            assert_eq!(normalize_registry(typed).as_deref(), Some(registry));
        }
        for bad in [
            "",
            "myregistry",
            "ghcr.io/org",
            "a b.io",
            "x.io:0",
            "x.io:99999",
            "x.io:",
            "u@x.io",
            ".io",
            "a..b",
        ] {
            assert_eq!(normalize_registry(bad), None, "{bad}");
        }
    }
}

//! Port forwards: a port on this computer that leads, through a server's SSH
//! connection, to something only that server can reach.

use serde::{Deserialize, Serialize};

use crate::{ServerId, is_valid_container_ref};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortForward {
    pub id: u32,
    pub server_id: ServerId,
    /// Port on this computer, always on 127.0.0.1.
    pub local_port: u16,
    pub target: ForwardTarget,
    /// Open whenever the server is connected.
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ForwardTarget {
    /// An address as the server sees it: `127.0.0.1` is the server itself.
    Host { host: String, port: u16 },
    /// A port of a container, published or not. By name: ids and addresses
    /// change when the container is created again.
    Container { name: String, port: u16 },
}

impl ForwardTarget {
    pub fn port(&self) -> u16 {
        match self {
            Self::Host { port, .. } | Self::Container { port, .. } => *port,
        }
    }

    /// Trims what was typed. `Err` names the field that is wrong.
    pub fn normalized(self) -> Result<Self, &'static str> {
        if self.port() == 0 {
            return Err("targetPort");
        }
        match self {
            Self::Host { host, port } => match normalize_host(&host) {
                Some(host) => Ok(Self::Host { host, port }),
                None => Err("host"),
            },
            Self::Container { name, .. } if !is_valid_container_ref(&name) => Err("container"),
            container => Ok(container),
        }
    }
}

impl std::fmt::Display for ForwardTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Host { host, port } if host.contains(':') => write!(f, "[{host}]:{port}"),
            Self::Host { host, port } => write!(f, "{host}:{port}"),
            Self::Container { name, port } => write!(f, "{name}:{port}"),
        }
    }
}

/// A host name or an IP address, without the brackets of `[::1]`.
fn normalize_host(input: &str) -> Option<String> {
    let s = input.trim();
    let bare = s
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(s);
    if bare.parse::<std::net::Ipv6Addr>().is_ok() {
        return Some(bare.to_owned());
    }
    let ok = !s.is_empty()
        && s.len() <= 253
        && !s.starts_with(['.', '-'])
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    ok.then(|| s.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(host: &str, port: u16) -> ForwardTarget {
        ForwardTarget::Host {
            host: host.into(),
            port,
        }
    }

    #[test]
    fn targets_are_checked() {
        assert_eq!(
            host(" db.internal ", 5432).normalized(),
            Ok(host("db.internal", 5432))
        );
        assert_eq!(host("[::1]", 80).normalized(), Ok(host("::1", 80)));
        assert_eq!(host("x", 0).normalized(), Err("targetPort"));
        for bad in ["", "a b", "http://x", "x:80", "x/y", "-oProxy", "[x]"] {
            assert_eq!(host(bad, 80).normalized(), Err("host"), "{bad}");
        }
        let container = |name: &str| ForwardTarget::Container {
            name: name.into(),
            port: 6379,
        };
        assert!(container("shop-api-cache-1").normalized().is_ok());
        assert_eq!(container("a/b").normalized(), Err("container"));
    }

    #[test]
    fn targets_read_like_addresses() {
        assert_eq!(host("::1", 80).to_string(), "[::1]:80");
        assert_eq!(host("10.0.0.2", 80).to_string(), "10.0.0.2:80");
    }
}

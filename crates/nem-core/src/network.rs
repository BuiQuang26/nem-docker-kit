//! Networks: the list, one network in depth, and the Networks screen's actions.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};

use serde::{Deserialize, Serialize};

use crate::ComposeRef;

/// Networks every daemon has and refuses to remove.
pub const PREDEFINED_NETWORKS: &[&str] = &["bridge", "host", "none"];

/// One address pool of a network (`IPAM.Config[]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpamPool {
    /// CIDR, `172.20.0.0/16`.
    pub subnet: Option<String>,
    pub gateway: Option<String>,
    /// Part of the subnet containers get addresses from.
    pub ip_range: Option<String>,
}

/// One item of `GET /networks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkSummary {
    /// 64 hex chars.
    pub id: String,
    pub name: String,
    /// `bridge`, `host`, `null`, `overlay`, `macvlan`, `ipvlan` or a plugin.
    pub driver: String,
    /// `local`, `swarm` or `global`.
    pub scope: String,
    /// Unix timestamp (seconds); 0 when the daemon does not say.
    pub created: i64,
    /// No route to the outside world.
    pub internal: bool,
    /// Standalone containers may join (overlay networks).
    pub attachable: bool,
    pub ipv6: bool,
    pub pools: Vec<IpamPool>,
    pub labels: BTreeMap<String, String>,
    /// Compose project that created it (`com.docker.compose.project`).
    pub compose_project: Option<String>,
    /// Made by Docker itself (`bridge`, `host`, `none`, swarm's `ingress`
    /// and `docker_gwbridge`): cannot or should not be removed.
    pub builtin: bool,
}

/// Fields of [`NetworkSummary`] as the daemon gives them; the rest is derived.
#[derive(Debug, Clone, Default)]
pub struct NetworkFields {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub scope: String,
    pub created: i64,
    pub internal: bool,
    pub attachable: bool,
    pub ingress: bool,
    pub ipv6: bool,
    pub pools: Vec<IpamPool>,
    pub labels: BTreeMap<String, String>,
}

impl NetworkSummary {
    pub fn new(f: NetworkFields) -> Self {
        Self {
            compose_project: f.labels.get(ComposeRef::PROJECT_LABEL).cloned(),
            builtin: is_predefined_network(&f.name) || f.ingress || f.name == "docker_gwbridge",
            id: f.id,
            name: f.name,
            driver: f.driver,
            scope: f.scope,
            created: f.created,
            internal: f.internal,
            attachable: f.attachable,
            ipv6: f.ipv6,
            pools: f.pools,
            labels: f.labels,
        }
    }
}

/// A container's endpoint on a network, as `GET /networks/{id}` lists it
/// (running containers only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkEndpoint {
    pub container_id: String,
    pub name: String,
    /// CIDR form, `172.20.0.4/16`.
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub mac: Option<String>,
}

/// What `GET /networks/{id}` says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDetail {
    #[serde(flatten)]
    pub network: NetworkSummary,
    /// `default`, or an IPAM plugin.
    pub ipam_driver: String,
    /// Driver options (`com.docker.network.bridge.name`, `parent`, …).
    pub options: BTreeMap<String, String>,
    pub endpoints: Vec<NetworkEndpoint>,
    /// The inspect JSON, pretty-printed.
    pub raw: String,
}

/// `POST /networks/create`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkCreate {
    pub name: String,
    /// `None`: `bridge`.
    pub driver: Option<String>,
    #[serde(default)]
    pub internal: bool,
    #[serde(default)]
    pub attachable: bool,
    #[serde(default)]
    pub ipv6: bool,
    /// `None`: the daemon picks a free subnet.
    pub subnet: Option<String>,
    pub gateway: Option<String>,
    pub ip_range: Option<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

/// `POST /networks/{id}/connect`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkConnect {
    /// Container id or name.
    pub container: String,
    /// Extra DNS names for the container on this network.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Fixed address; only on a network with a subnet set by the user.
    pub ipv4: Option<String>,
}

/// Outcome of pruning networks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworksRemoved {
    /// Names of the removed networks.
    pub deleted: Vec<String>,
}

pub fn is_predefined_network(name: &str) -> bool {
    PREDEFINED_NETWORKS.contains(&name)
}

/// A network name or id: `[a-zA-Z0-9][a-zA-Z0-9_.-]*`, at most 255 chars.
/// Names end up in API paths, so anything else is refused before a
/// request is made.
pub fn is_valid_network_ref(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// A DNS alias for a container: same characters as a network name.
pub fn is_valid_alias(s: &str) -> bool {
    is_valid_network_ref(s) && s.len() <= 63
}

/// `10.0.0.0/24` or `fd00::/64`: an address and a prefix that fits it.
pub fn parse_cidr(s: &str) -> Option<(IpAddr, u8)> {
    let (addr, prefix) = s.split_once('/')?;
    let addr: IpAddr = addr.parse().ok()?;
    if prefix.is_empty() || prefix.len() > 3 || !prefix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let prefix: u8 = prefix.parse().ok()?;
    let max = if addr.is_ipv4() { 32 } else { 128 };
    (prefix <= max).then_some((addr, prefix))
}

/// Whether `ip` lies inside the `net/prefix` block.
pub fn cidr_contains(net: IpAddr, prefix: u8, ip: IpAddr) -> bool {
    match (net, ip) {
        (IpAddr::V4(n), IpAddr::V4(i)) => {
            let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
            u32::from(n) & mask == u32::from(i) & mask
        }
        (IpAddr::V6(n), IpAddr::V6(i)) => {
            let mask = u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0);
            u128::from(n) & mask == u128::from(i) & mask
        }
        _ => false,
    }
}

/// Whether `addr/prefix` names a block (`10.0.0.0/24`), not an address in
/// one (`10.0.0.5/24`). Docker refuses the latter as a subnet.
pub fn is_block_start(addr: IpAddr, prefix: u8) -> bool {
    match addr {
        IpAddr::V4(a) => {
            let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
            u32::from(a) & !mask == 0
        }
        IpAddr::V6(a) => {
            let mask = u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0);
            u128::from(a) & !mask == 0
        }
    }
}

pub fn parse_ipv4(s: &str) -> Option<Ipv4Addr> {
    s.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_refs() {
        for ok in ["bridge", "shop-api_default", "a", "n.1", &"f".repeat(64)] {
            assert!(is_valid_network_ref(ok), "{ok}");
        }
        for bad in ["", "-x", "_x", "a/b", "../x", "a b", "a?b", "ä1"] {
            assert!(!is_valid_network_ref(bad), "{bad}");
        }
        assert!(!is_valid_alias(&"a".repeat(64)));
    }

    #[test]
    fn cidrs() {
        let (net, p) = parse_cidr("10.89.0.0/24").unwrap();
        assert_eq!(p, 24);
        assert!(cidr_contains(net, p, "10.89.0.254".parse().unwrap()));
        assert!(!cidr_contains(net, p, "10.89.1.1".parse().unwrap()));
        assert!(!cidr_contains(net, p, "fd00::1".parse().unwrap()));
        let (net6, p6) = parse_cidr("fd00:1::/64").unwrap();
        assert!(cidr_contains(net6, p6, "fd00:1::5".parse().unwrap()));
        assert!(cidr_contains(net, 0, "1.2.3.4".parse().unwrap()));
        assert!(is_block_start(net, p));
        assert!(!is_block_start("10.89.0.5".parse().unwrap(), 24));
        assert!(is_block_start("10.89.0.5".parse().unwrap(), 32));
        assert!(is_block_start(net6, p6));
        for bad in [
            "10.0.0.0",
            "10.0.0.0/33",
            "10.0.0/24",
            "x/8",
            "10.0.0.0/",
            "fd00::/129",
        ] {
            assert!(parse_cidr(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn derived_fields() {
        let mut labels = BTreeMap::new();
        labels.insert(ComposeRef::PROJECT_LABEL.into(), "shop-api".into());
        let n = NetworkSummary::new(NetworkFields {
            name: "shop-api_default".into(),
            labels,
            ..Default::default()
        });
        assert_eq!(n.compose_project.as_deref(), Some("shop-api"));
        assert!(!n.builtin);
        for name in ["bridge", "host", "none", "docker_gwbridge"] {
            let n = NetworkSummary::new(NetworkFields {
                name: name.into(),
                ..Default::default()
            });
            assert!(n.builtin, "{name}");
        }
        let ingress = NetworkSummary::new(NetworkFields {
            name: "my-ingress".into(),
            ingress: true,
            ..Default::default()
        });
        assert!(ingress.builtin);
    }
}

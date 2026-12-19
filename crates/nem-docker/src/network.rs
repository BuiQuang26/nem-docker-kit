//! Parsing for networks: list, inspect, create, prune.

use std::collections::BTreeMap;

use nem_core::{IpamPool, NetworkDetail, NetworkEndpoint, NetworkFields, NetworkSummary};
use nem_core::{NetworkCreate, NetworksRemoved};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::DockerError;
use crate::parse::unix_from_rfc3339;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawNetwork {
    #[serde(default)]
    name: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    created: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    driver: String,
    #[serde(rename = "EnableIPv6", default)]
    enable_ipv6: bool,
    #[serde(rename = "IPAM", default)]
    ipam: Option<RawIpam>,
    #[serde(default)]
    internal: bool,
    #[serde(default)]
    attachable: bool,
    #[serde(default)]
    ingress: bool,
    #[serde(default)]
    containers: Option<BTreeMap<String, RawEndpoint>>,
    #[serde(default)]
    options: Option<BTreeMap<String, String>>,
    #[serde(default)]
    labels: Option<BTreeMap<String, String>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
struct RawIpam {
    #[serde(default)]
    driver: String,
    #[serde(default)]
    config: Option<Vec<RawPool>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawPool {
    #[serde(default)]
    subnet: String,
    #[serde(default)]
    gateway: String,
    #[serde(rename = "IPRange", default)]
    ip_range: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawEndpoint {
    #[serde(default)]
    name: String,
    #[serde(default)]
    mac_address: String,
    #[serde(rename = "IPv4Address", default)]
    ipv4_address: String,
    #[serde(rename = "IPv6Address", default)]
    ipv6_address: String,
}

fn some(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_owned())
}

fn summary(raw: &RawNetwork) -> NetworkSummary {
    let pools = raw
        .ipam
        .as_ref()
        .and_then(|i| i.config.as_ref())
        .map(|c| {
            c.iter()
                .map(|p| IpamPool {
                    subnet: some(&p.subnet),
                    gateway: some(&p.gateway),
                    ip_range: some(&p.ip_range),
                })
                .collect()
        })
        .unwrap_or_default();
    NetworkSummary::new(NetworkFields {
        id: raw.id.clone(),
        name: raw.name.clone(),
        driver: raw.driver.clone(),
        scope: raw.scope.clone(),
        // `host` and `none` say 0001-01-01 on some daemons.
        created: unix_from_rfc3339(&raw.created)
            .filter(|t| *t > 0)
            .unwrap_or(0),
        internal: raw.internal,
        attachable: raw.attachable,
        ingress: raw.ingress,
        ipv6: raw.enable_ipv6,
        pools,
        labels: raw.labels.clone().unwrap_or_default(),
    })
}

/// `GET /networks`.
pub fn list_from_json(body: &[u8]) -> Result<Vec<NetworkSummary>, DockerError> {
    let raw: Option<Vec<RawNetwork>> = serde_json::from_slice(body)?;
    Ok(raw.unwrap_or_default().iter().map(summary).collect())
}

/// `GET /networks/{id}`.
pub fn detail_from_json(body: &[u8]) -> Result<NetworkDetail, DockerError> {
    let v: Value = serde_json::from_slice(body)?;
    let raw: RawNetwork = serde_json::from_value(v.clone())?;
    let mut endpoints: Vec<NetworkEndpoint> = raw
        .containers
        .iter()
        .flatten()
        .map(|(id, e)| NetworkEndpoint {
            container_id: id.clone(),
            name: e.name.clone(),
            ipv4: some(&e.ipv4_address),
            ipv6: some(&e.ipv6_address),
            mac: some(&e.mac_address),
        })
        .collect();
    endpoints.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(NetworkDetail {
        network: summary(&raw),
        ipam_driver: raw
            .ipam
            .as_ref()
            .map(|i| i.driver.clone())
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "default".into()),
        options: raw.options.clone().unwrap_or_default(),
        endpoints,
        raw: serde_json::to_string_pretty(&v)?,
    })
}

/// Body of `POST /networks/create`.
pub fn create_body(spec: &NetworkCreate) -> Value {
    let mut body = json!({
        "Name": spec.name,
        "Driver": spec.driver.as_deref().unwrap_or("bridge"),
        "Internal": spec.internal,
        "Attachable": spec.attachable,
        "EnableIPv6": spec.ipv6,
        "Labels": spec.labels,
        "Options": spec.options,
        // Before API 1.44 the daemon allows two networks with one name
        // unless asked; later ones refuse always and ignore this.
        "CheckDuplicate": true,
    });
    if let Some(subnet) = &spec.subnet {
        let mut pool = json!({ "Subnet": subnet });
        if let Some(g) = &spec.gateway {
            pool["Gateway"] = g.as_str().into();
        }
        if let Some(r) = &spec.ip_range {
            pool["IPRange"] = r.as_str().into();
        }
        body["IPAM"] = json!({ "Driver": "default", "Config": [pool] });
    }
    body
}

/// `POST /networks/create` answers `{"Id": "...", "Warning": ""}`.
pub fn created_id(body: &[u8]) -> Result<String, DockerError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Raw {
        id: String,
    }
    Ok(serde_json::from_slice::<Raw>(body)?.id)
}

/// `POST /networks/prune`: `{"NetworksDeleted": [...] | null}`.
pub fn pruned_from_json(body: &[u8]) -> Result<NetworksRemoved, DockerError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Raw {
        #[serde(default)]
        networks_deleted: Option<Vec<String>>,
    }
    let raw: Raw = serde_json::from_slice(body)?;
    Ok(NetworksRemoved {
        deleted: raw.networks_deleted.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOP: &str = r#"{
      "Name": "shop-api_default", "Id": "7d2c",
      "Created": "2024-12-16T10:00:00.123456789+07:00", "Scope": "local", "Driver": "bridge",
      "EnableIPv6": false,
      "IPAM": {"Driver": "default", "Options": null,
               "Config": [{"Subnet": "172.20.0.0/16", "Gateway": "172.20.0.1"}]},
      "Internal": false, "Attachable": false, "Ingress": false,
      "Containers": {
        "c2": {"Name": "shop-api-web-1", "EndpointID": "e2", "MacAddress": "02:42:ac:14:00:03",
               "IPv4Address": "172.20.0.3/16", "IPv6Address": ""},
        "c1": {"Name": "shop-api-cache-1", "EndpointID": "e1", "MacAddress": "02:42:ac:14:00:02",
               "IPv4Address": "172.20.0.2/16", "IPv6Address": ""}
      },
      "Options": {"com.docker.network.bridge.name": "br-7d2c"},
      "Labels": {"com.docker.compose.project": "shop-api", "com.docker.compose.network": "default"}
    }"#;

    #[test]
    fn lists_networks() {
        let body = format!(
            r#"[{SHOP}, {{"Name": "host", "Id": "aa", "Created": "0001-01-01T00:00:00Z", "Scope": "local",
                 "Driver": "host", "IPAM": {{"Driver": "default", "Config": null}}, "Containers": {{}},
                 "Labels": {{}}}}]"#
        );
        let list = list_from_json(body.as_bytes()).unwrap();
        assert_eq!(list.len(), 2);
        let shop = &list[0];
        assert_eq!(shop.compose_project.as_deref(), Some("shop-api"));
        assert_eq!(shop.created, 1_734_318_000);
        assert_eq!(shop.pools[0].subnet.as_deref(), Some("172.20.0.0/16"));
        assert_eq!(shop.pools[0].ip_range, None);
        assert!(!shop.builtin);
        let host = &list[1];
        assert!(host.builtin);
        assert_eq!(host.created, 0);
        assert!(host.pools.is_empty());
        assert!(list_from_json(b"null").unwrap().is_empty());
    }

    #[test]
    fn inspects_a_network() {
        let d = detail_from_json(SHOP.as_bytes()).unwrap();
        assert_eq!(d.ipam_driver, "default");
        assert_eq!(d.endpoints.len(), 2);
        assert_eq!(d.endpoints[0].name, "shop-api-cache-1", "sorted by name");
        assert_eq!(d.endpoints[0].ipv4.as_deref(), Some("172.20.0.2/16"));
        assert_eq!(d.endpoints[0].ipv6, None);
        assert_eq!(d.options["com.docker.network.bridge.name"], "br-7d2c");
        assert!(d.raw.contains("\"Containers\""));
    }

    #[test]
    fn create_body_and_answers() {
        let mut spec = NetworkCreate {
            name: "backend".into(),
            internal: true,
            ..Default::default()
        };
        let b = create_body(&spec);
        assert_eq!(b["Driver"], "bridge");
        assert_eq!(b["Internal"], true);
        assert!(b.get("IPAM").is_none(), "daemon picks the subnet");
        spec.subnet = Some("10.89.0.0/24".into());
        spec.gateway = Some("10.89.0.1".into());
        let b = create_body(&spec);
        assert_eq!(b["IPAM"]["Config"][0]["Subnet"], "10.89.0.0/24");
        assert_eq!(b["IPAM"]["Config"][0]["Gateway"], "10.89.0.1");
        assert!(b["IPAM"]["Config"][0].get("IPRange").is_none());

        assert_eq!(
            created_id(br#"{"Id": "abc", "Warning": ""}"#).unwrap(),
            "abc"
        );
        let p = pruned_from_json(br#"{"NetworksDeleted": ["a", "b"]}"#).unwrap();
        assert_eq!(p.deleted, ["a", "b"]);
        assert!(
            pruned_from_json(br#"{"NetworksDeleted": null}"#)
                .unwrap()
                .deleted
                .is_empty()
        );
    }
}

//! Read the hosts of an OpenSSH client config (`~/.ssh/config`) so they can
//! be imported as server profiles.
//!
//! Only what an import needs: concrete `Host` aliases (no wildcards) with
//! HostName, User, Port, IdentityFile and ProxyJump. `Match` blocks and
//! `Include` are skipped; `Host *` defaults are applied to the others, with
//! first-value-wins like OpenSSH.

use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConfigHost {
    pub alias: String,
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
}

#[derive(Default)]
struct Block {
    patterns: Vec<String>,
    host: SshConfigHost,
}

/// Parse config text. Hosts come back in file order.
pub fn parse_ssh_config(text: &str) -> Vec<SshConfigHost> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut in_match = false;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // `Key value`, `Key=value` or `Key = value`
        let (key, value) = match line.split_once(|c: char| c.is_whitespace() || c == '=') {
            Some((k, v)) => (
                k,
                v.trim_start_matches(|c: char| c.is_whitespace() || c == '='),
            ),
            None => continue,
        };
        let value = value.trim().trim_matches('"');

        match key.to_ascii_lowercase().as_str() {
            "host" => {
                in_match = false;
                blocks.push(Block {
                    patterns: value.split_whitespace().map(str::to_owned).collect(),
                    host: SshConfigHost::default(),
                });
            }
            "match" => in_match = true,
            _ if in_match => {}
            k => {
                let Some(block) = blocks.last_mut() else {
                    continue; // options before the first Host apply to all; ignored
                };
                let h = &mut block.host;
                match k {
                    "hostname" => set(&mut h.host_name, value),
                    "user" => set(&mut h.user, value),
                    "port" => {
                        if h.port.is_none() {
                            h.port = value.parse().ok();
                        }
                    }
                    "identityfile" => set(&mut h.identity_file, value),
                    "proxyjump" if !value.eq_ignore_ascii_case("none") => {
                        set(&mut h.proxy_jump, value)
                    }
                    _ => {}
                }
            }
        }
    }

    let is_pattern = |p: &str| p.contains(['*', '?', '!']);
    let defaults: Vec<&SshConfigHost> = blocks
        .iter()
        .filter(|b| b.patterns.iter().any(|p| p == "*"))
        .map(|b| &b.host)
        .collect();

    let mut out: Vec<SshConfigHost> = Vec::new();
    for block in &blocks {
        for alias in block.patterns.iter().filter(|p| !is_pattern(p)) {
            if out.iter().any(|h| &h.alias == alias) {
                continue;
            }
            let mut h = block.host.clone();
            h.alias = alias.clone();
            for d in &defaults {
                h.user = h.user.or_else(|| d.user.clone());
                h.port = h.port.or(d.port);
                h.identity_file = h.identity_file.or_else(|| d.identity_file.clone());
                h.proxy_jump = h.proxy_jump.or_else(|| d.proxy_jump.clone());
            }
            out.push(h);
        }
    }
    out
}

fn set(slot: &mut Option<String>, value: &str) {
    if slot.is_none() && !value.is_empty() {
        *slot = Some(value.to_owned());
    }
}

/// Read and parse `~/.ssh/config`. A missing file is an empty list.
pub fn read_user_ssh_config() -> std::io::Result<Vec<SshConfigHost>> {
    let path = crate::auth::expand_home(std::path::Path::new("~/.ssh/config"));
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(parse_ssh_config(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hosts_with_defaults_and_skips_patterns() {
        let cfg = r#"
# comment
Host prod-api prod-api-alias
    HostName 10.0.1.12
    User deploy
    Port 2222
    IdentityFile ~/.ssh/prod_ed25519

Host staging
  hostname=staging.example.com
  ProxyJump bastion@jump.example.com:22

Match host *.internal
  User ignored

Host *.example.com
  User nobody

Host *
  User me
  IdentityFile "~/.ssh/id_ed25519"
"#;
        let hosts = parse_ssh_config(cfg);
        let aliases: Vec<_> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(aliases, ["prod-api", "prod-api-alias", "staging"]);

        assert_eq!(hosts[0].host_name.as_deref(), Some("10.0.1.12"));
        assert_eq!(hosts[0].user.as_deref(), Some("deploy"));
        assert_eq!(hosts[0].port, Some(2222));
        assert_eq!(
            hosts[0].identity_file.as_deref(),
            Some("~/.ssh/prod_ed25519")
        );

        assert_eq!(hosts[2].host_name.as_deref(), Some("staging.example.com"));
        assert_eq!(hosts[2].user.as_deref(), Some("me"), "from Host *");
        assert_eq!(hosts[2].identity_file.as_deref(), Some("~/.ssh/id_ed25519"));
        assert_eq!(
            hosts[2].proxy_jump.as_deref(),
            Some("bastion@jump.example.com:22")
        );
    }
}

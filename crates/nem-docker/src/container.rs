//! Parsing for one container: inspect, logs and stats.

use std::collections::BTreeMap;

use nem_core::{
    ComposeRef, ContainerDetail, ContainerState, ContainerStats, LogLine, LogStream, MountInfo,
    NetworkAttachment, PortMapping,
};
use serde_json::Value;

use crate::DockerError;
use crate::parse::unix_from_rfc3339;

// ----- inspect -----

fn str_at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    path.iter()
        .try_fold(v, |v, k| v.get(k))?
        .as_str()
        .filter(|s| !s.is_empty())
}

fn owned_at(v: &Value, path: &[&str]) -> Option<String> {
    str_at(v, path).map(str::to_owned)
}

fn u64_at(v: &Value, path: &[&str]) -> Option<u64> {
    path.iter().try_fold(v, |v, k| v.get(k))?.as_u64()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Docker writes `0001-01-01T00:00:00Z` for "never".
fn time_at(v: &Value, path: &[&str]) -> Option<i64> {
    let s = str_at(v, path)?;
    if s.starts_with("0001-") {
        return None;
    }
    unix_from_rfc3339(s)
}

/// `GET /containers/{id}/json`.
pub fn inspect_from_json(body: &[u8]) -> Result<ContainerDetail, DockerError> {
    let v: Value = serde_json::from_slice(body)?;
    let state = ContainerState::from_docker(str_at(&v, &["State", "Status"]).unwrap_or(""));

    let labels: BTreeMap<String, String> = v
        .pointer("/Config/Labels")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();

    let mut command = strings(v.pointer("/Config/Entrypoint"));
    command.extend(strings(v.pointer("/Config/Cmd")));

    let mut ports = Vec::new();
    if let Some(map) = v
        .pointer("/NetworkSettings/Ports")
        .and_then(Value::as_object)
    {
        for (key, bindings) in map {
            let (port, protocol) = key.split_once('/').unwrap_or((key, "tcp"));
            let Ok(private_port) = port.parse::<u16>() else {
                continue;
            };
            let bound = bindings.as_array().filter(|b| !b.is_empty());
            match bound {
                None => ports.push(PortMapping {
                    ip: None,
                    private_port,
                    public_port: None,
                    protocol: protocol.to_owned(),
                }),
                Some(list) => {
                    for b in list {
                        ports.push(PortMapping {
                            ip: owned_at(b, &["HostIp"]),
                            private_port,
                            public_port: str_at(b, &["HostPort"]).and_then(|p| p.parse().ok()),
                            protocol: protocol.to_owned(),
                        });
                    }
                }
            }
        }
    }
    // IPv4 and IPv6 bindings of one mapping show once.
    ports.sort_by_key(|p| (p.private_port, p.public_port, p.protocol.clone()));
    ports.dedup_by(|a, b| {
        a.private_port == b.private_port
            && a.public_port == b.public_port
            && a.protocol == b.protocol
    });

    let mounts = v
        .get("Mounts")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|m| MountInfo {
                    kind: owned_at(m, &["Type"]).unwrap_or_else(|| "bind".into()),
                    name: owned_at(m, &["Name"]),
                    source: owned_at(m, &["Source"]).unwrap_or_default(),
                    destination: owned_at(m, &["Destination"]).unwrap_or_default(),
                    read_only: m.get("RW").and_then(Value::as_bool) == Some(false),
                })
                .collect()
        })
        .unwrap_or_default();

    let networks = v
        .pointer("/NetworkSettings/Networks")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .map(|(name, n)| NetworkAttachment {
                    name: name.clone(),
                    ip: owned_at(n, &["IPAddress"]),
                    gateway: owned_at(n, &["Gateway"]),
                    mac: owned_at(n, &["MacAddress"]),
                    aliases: strings(n.get("Aliases")),
                })
                .collect()
        })
        .unwrap_or_default();

    let running = matches!(state, ContainerState::Running | ContainerState::Paused);
    let exit_code = (!running)
        .then(|| v.pointer("/State/ExitCode").and_then(Value::as_i64))
        .flatten()
        .filter(|_| time_at(&v, &["State", "FinishedAt"]).is_some())
        .map(|c| c as i32);

    Ok(ContainerDetail {
        id: owned_at(&v, &["Id"]).unwrap_or_default(),
        name: str_at(&v, &["Name"])
            .unwrap_or("")
            .trim_start_matches('/')
            .to_owned(),
        image: owned_at(&v, &["Config", "Image"]).unwrap_or_default(),
        image_id: owned_at(&v, &["Image"]).unwrap_or_default(),
        state,
        started_at: time_at(&v, &["State", "StartedAt"]),
        finished_at: time_at(&v, &["State", "FinishedAt"]),
        exit_code,
        oom_killed: v.pointer("/State/OOMKilled").and_then(Value::as_bool) == Some(true),
        error: owned_at(&v, &["State", "Error"]),
        health: owned_at(&v, &["State", "Health", "Status"]),
        restart_count: u64_at(&v, &["RestartCount"]).unwrap_or(0) as u32,
        restart_policy: owned_at(&v, &["HostConfig", "RestartPolicy", "Name"])
            .unwrap_or_else(|| "no".into()),
        created: time_at(&v, &["Created"]).unwrap_or(0),
        command: command.join(" "),
        working_dir: owned_at(&v, &["Config", "WorkingDir"]),
        user: owned_at(&v, &["Config", "User"]),
        hostname: owned_at(&v, &["Config", "Hostname"]),
        tty: v.pointer("/Config/Tty").and_then(Value::as_bool) == Some(true),
        env: strings(v.pointer("/Config/Env")),
        compose: ComposeRef::from_labels(&labels),
        labels,
        ports,
        mounts,
        networks,
        memory_limit: u64_at(&v, &["HostConfig", "Memory"]).filter(|&m| m > 0),
        cpu_limit: u64_at(&v, &["HostConfig", "NanoCpus"])
            .filter(|&n| n > 0)
            .map(|n| n as f64 / 1e9),
        raw: serde_json::to_string_pretty(&v)?,
    })
}

// ----- logs -----

/// `GET /containers/{id}/logs?timestamps=true`.
///
/// Without a TTY the daemon multiplexes stdout and stderr in frames
/// (`[stream, 0, 0, 0, len_be32] payload`); with a TTY it sends raw bytes.
/// The frame header cannot start a text stream, so it is detected here
/// rather than asking `inspect` first.
pub fn logs_from_bytes(body: &[u8]) -> Vec<LogLine> {
    let mut out = Vec::new();
    if is_multiplexed(body) {
        let mut rest = body;
        while rest.len() >= 8 {
            let stream = if rest[0] == 2 {
                LogStream::Stderr
            } else {
                LogStream::Stdout
            };
            let len = u32::from_be_bytes([rest[4], rest[5], rest[6], rest[7]]) as usize;
            let end = (8 + len).min(rest.len());
            push_lines(&mut out, stream, &rest[8..end]);
            rest = &rest[end..];
        }
    } else {
        push_lines(&mut out, LogStream::Stdout, body);
    }
    out
}

fn is_multiplexed(body: &[u8]) -> bool {
    body.len() >= 8 && matches!(body[0], 0..=2) && body[1..4] == [0, 0, 0]
}

fn push_lines(out: &mut Vec<LogLine>, stream: LogStream, payload: &[u8]) {
    let text = String::from_utf8_lossy(payload);
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if raw.is_empty() {
            continue;
        }
        let (ts, line) = split_timestamp(raw);
        out.push(LogLine {
            stream,
            ts,
            text: strip_ansi(line),
        });
    }
}

/// `2024-12-19T10:21:03.112000000Z message` → (timestamp, message).
fn split_timestamp(line: &str) -> (Option<String>, &str) {
    match line.split_once(' ') {
        Some((ts, rest)) if looks_like_timestamp(ts) => (Some(ts.to_owned()), rest),
        _ if looks_like_timestamp(line) => (Some(line.to_owned()), ""),
        _ => (None, line),
    }
}

fn looks_like_timestamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 20 && b[4] == b'-' && b[7] == b'-' && b[10] == b'T' && s.ends_with('Z')
}

/// Drops CSI / OSC escape sequences (colours, cursor moves).
fn strip_ansi(s: &str) -> String {
    if !s.contains('\x1b') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                // Parameters, then one final byte in @..~.
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                // OSC: until BEL or ESC \.
                while let Some(c) = chars.next() {
                    if c == '\x07' {
                        break;
                    }
                    if c == '\x1b' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// A log timestamp as the `since` query value: `secs.nanos`.
pub fn since_param(ts: &str) -> Option<String> {
    let secs = unix_from_rfc3339(ts)?;
    let frac: String = ts
        .get(19..)
        .and_then(|r| r.strip_prefix('.'))
        .map(|r| r.chars().take_while(char::is_ascii_digit).collect())
        .unwrap_or_default();
    Some(format!("{secs}.{frac:0<9}"))
}

// ----- stats -----

/// `GET /containers/{id}/stats?stream=false`.
pub fn stats_from_json(body: &[u8]) -> Result<ContainerStats, DockerError> {
    let v: Value = serde_json::from_slice(body)?;
    let num = |p: &str| v.pointer(p).and_then(Value::as_u64);

    let cpu_total = num("/cpu_stats/cpu_usage/total_usage").unwrap_or(0);
    let system_cpu = num("/cpu_stats/system_cpu_usage").unwrap_or(0);
    let online_cpus = num("/cpu_stats/online_cpus")
        .or_else(|| {
            v.pointer("/cpu_stats/cpu_usage/percpu_usage")
                .and_then(Value::as_array)
                .map(|a| a.len() as u64)
        })
        .unwrap_or(1)
        .max(1) as u32;

    // Same formula as `docker stats`.
    let cpu_percent = match (
        num("/precpu_stats/cpu_usage/total_usage"),
        num("/precpu_stats/system_cpu_usage"),
    ) {
        (Some(pre), Some(pre_sys)) if pre_sys > 0 && system_cpu > pre_sys => {
            let cpu = cpu_total.saturating_sub(pre) as f64;
            let sys = (system_cpu - pre_sys) as f64;
            Some(cpu / sys * f64::from(online_cpus) * 100.0)
        }
        _ => None,
    };

    // cgroup v2 reports `inactive_file`, v1 `total_inactive_file`.
    let usage = num("/memory_stats/usage").unwrap_or(0);
    let cache = num("/memory_stats/stats/inactive_file")
        .or_else(|| num("/memory_stats/stats/total_inactive_file"))
        .unwrap_or(0);

    let (mut net_rx, mut net_tx) = (0, 0);
    if let Some(nets) = v.get("networks").and_then(Value::as_object) {
        for n in nets.values() {
            net_rx += n.get("rx_bytes").and_then(Value::as_u64).unwrap_or(0);
            net_tx += n.get("tx_bytes").and_then(Value::as_u64).unwrap_or(0);
        }
    }

    let (mut blk_read, mut blk_write) = (0, 0);
    if let Some(ops) = v
        .pointer("/blkio_stats/io_service_bytes_recursive")
        .and_then(Value::as_array)
    {
        for op in ops {
            let value = op.get("value").and_then(Value::as_u64).unwrap_or(0);
            match op
                .get("op")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase)
            {
                Some(o) if o == "read" => blk_read += value,
                Some(o) if o == "write" => blk_write += value,
                _ => {}
            }
        }
    }

    let read_ms = v
        .get("read")
        .and_then(Value::as_str)
        .filter(|s| !s.starts_with("0001-"))
        .and_then(|s| {
            let secs = unix_from_rfc3339(s)?;
            let ms = s
                .get(19..)
                .and_then(|r| r.strip_prefix('.'))
                .map(|r| {
                    let d: String = r.chars().take_while(char::is_ascii_digit).take(3).collect();
                    format!("{d:0<3}").parse::<i64>().unwrap_or(0)
                })
                .unwrap_or(0);
            Some(secs * 1000 + ms)
        })
        .unwrap_or(0);

    Ok(ContainerStats {
        read_ms,
        cpu_percent,
        cpu_total,
        system_cpu,
        online_cpus,
        mem_used: usage.saturating_sub(cache),
        mem_limit: num("/memory_stats/limit").unwrap_or(0),
        net_rx,
        net_tx,
        blk_read,
        blk_write,
        pids: num("/pids_stats/current"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(stream: u8, text: &str) -> Vec<u8> {
        let mut f = vec![stream, 0, 0, 0];
        f.extend((text.len() as u32).to_be_bytes());
        f.extend(text.as_bytes());
        f
    }

    #[test]
    fn splits_multiplexed_logs_by_stream() {
        let mut body = frame(1, "2024-12-19T10:21:03.112000000Z GET /healthz 200\n");
        body.extend(frame(
            2,
            "2024-12-19T10:21:04.000000000Z \x1b[31mERROR\x1b[0m boom\n",
        ));
        let lines = logs_from_bytes(&body);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].stream, LogStream::Stdout);
        assert_eq!(
            lines[0].ts.as_deref(),
            Some("2024-12-19T10:21:03.112000000Z")
        );
        assert_eq!(lines[0].text, "GET /healthz 200");
        assert_eq!(lines[1].stream, LogStream::Stderr);
        assert_eq!(lines[1].text, "ERROR boom");
    }

    #[test]
    fn reads_tty_logs_as_plain_text() {
        let body =
            b"2024-12-19T10:21:03.112000000Z hello\r\n2024-12-19T10:21:04.000000000Z \r\nno stamp";
        let lines = logs_from_bytes(body);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].text, "hello");
        assert_eq!(lines[1].text, "");
        assert_eq!(lines[2].ts, None);
        assert_eq!(lines[2].text, "no stamp");
    }

    #[test]
    fn since_keeps_nanoseconds() {
        assert_eq!(
            since_param("2024-12-19T10:21:03.112000000Z").as_deref(),
            Some("1734603663.112000000")
        );
        assert_eq!(
            since_param("2024-12-19T10:21:03Z").as_deref(),
            Some("1734603663.000000000")
        );
    }

    #[test]
    fn computes_stats_like_docker_stats() {
        let body = br#"{
          "read": "2024-12-19T10:21:03.250Z",
          "pids_stats": {"current": 12},
          "networks": {"eth0": {"rx_bytes": 1000, "tx_bytes": 400}, "eth1": {"rx_bytes": 24, "tx_bytes": 0}},
          "blkio_stats": {"io_service_bytes_recursive": [
            {"major": 8, "minor": 0, "op": "read", "value": 4096},
            {"major": 8, "minor": 0, "op": "write", "value": 8192}
          ]},
          "cpu_stats": {"cpu_usage": {"total_usage": 2000000}, "system_cpu_usage": 120000000, "online_cpus": 2},
          "precpu_stats": {"cpu_usage": {"total_usage": 1000000}, "system_cpu_usage": 100000000},
          "memory_stats": {"usage": 340000000, "limit": 1073741824, "stats": {"inactive_file": 6000000}}
        }"#;
        let s = stats_from_json(body).unwrap();
        assert_eq!(s.cpu_percent, Some(10.0));
        assert_eq!(s.mem_used, 334_000_000);
        assert_eq!((s.net_rx, s.net_tx), (1024, 400));
        assert_eq!((s.blk_read, s.blk_write), (4096, 8192));
        assert_eq!(s.pids, Some(12));
        assert_eq!(s.read_ms, 1_734_603_663_250);
    }

    #[test]
    fn one_shot_stats_have_no_cpu_percent() {
        let body = br#"{"read":"2024-12-19T10:21:03Z","cpu_stats":{"cpu_usage":{"total_usage":5},"system_cpu_usage":9,"online_cpus":4},"precpu_stats":{"cpu_usage":{"total_usage":0}},"memory_stats":{}}"#;
        let s = stats_from_json(body).unwrap();
        assert_eq!(s.cpu_percent, None);
        assert_eq!(s.online_cpus, 4);
    }

    #[test]
    fn inspects_a_compose_container() {
        let body = br#"{
          "Id": "a1f3c9e2b7d4",
          "Name": "/shop-api-api-1",
          "Image": "sha256:feed",
          "Created": "2024-12-16T10:00:00.5Z",
          "RestartCount": 2,
          "State": {"Status": "exited", "ExitCode": 137, "OOMKilled": true, "Error": "",
                    "StartedAt": "2024-12-16T10:00:01Z", "FinishedAt": "2024-12-19T10:00:00Z"},
          "HostConfig": {"RestartPolicy": {"Name": "unless-stopped"}, "Memory": 1073741824, "NanoCpus": 2000000000},
          "Config": {"Image": "ghcr.io/nem/shop-api:1.8.2", "Env": ["A=1", "SECRET=x"], "Tty": false,
                     "Entrypoint": ["/entry.sh"], "Cmd": ["serve", "--port", "80"],
                     "Labels": {"com.docker.compose.project": "shop-api", "com.docker.compose.service": "api"}},
          "Mounts": [{"Type": "volume", "Name": "shop_data", "Source": "/var/lib/docker/volumes/shop_data/_data",
                      "Destination": "/data", "RW": true},
                     {"Type": "bind", "Source": "/srv/conf", "Destination": "/conf", "RW": false}],
          "NetworkSettings": {
            "Ports": {"80/tcp": [{"HostIp": "0.0.0.0", "HostPort": "8080"}, {"HostIp": "::", "HostPort": "8080"}],
                      "9000/tcp": null},
            "Networks": {"shop-api_default": {"IPAddress": "172.20.0.4", "Gateway": "172.20.0.1",
                                              "MacAddress": "", "Aliases": ["api"]}}
          }
        }"#;
        let d = inspect_from_json(body).unwrap();
        assert_eq!(d.name, "shop-api-api-1");
        assert_eq!(d.state, ContainerState::Exited);
        assert_eq!(d.exit_code, Some(137));
        assert!(d.oom_killed);
        assert_eq!(d.error, None);
        assert_eq!(d.restart_policy, "unless-stopped");
        assert_eq!(d.command, "/entry.sh serve --port 80");
        assert_eq!(d.compose.as_ref().unwrap().project, "shop-api");
        assert_eq!(d.ports.len(), 2);
        assert_eq!(d.ports[0].public_port, Some(8080));
        assert_eq!(d.ports[1].public_port, None);
        assert!(d.mounts[1].read_only);
        assert_eq!(d.networks[0].ip.as_deref(), Some("172.20.0.4"));
        assert_eq!(d.networks[0].mac, None);
        assert_eq!(d.memory_limit, Some(1 << 30));
        assert_eq!(d.cpu_limit, Some(2.0));
        assert!(d.raw.contains("\"Id\""));
    }
}

//! `docker run`: what a new container is made from.

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

/// Smallest memory limit the daemon accepts.
pub const MIN_MEMORY: u64 = 6 * 1024 * 1024;

/// When the daemon starts the container again by itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestartPolicy {
    #[default]
    No,
    Always,
    UnlessStopped,
    OnFailure,
}

impl RestartPolicy {
    /// `HostConfig.RestartPolicy.Name`.
    pub fn api_name(self) -> &'static str {
        match self {
            Self::No => "no",
            Self::Always => "always",
            Self::UnlessStopped => "unless-stopped",
            Self::OnFailure => "on-failure",
        }
    }
}

/// `-p [ip:][host]:container/protocol`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortPublish {
    /// `None`: every address of the host.
    #[serde(default)]
    pub host_ip: Option<String>,
    /// `None`: the daemon picks a free port.
    #[serde(default)]
    pub host_port: Option<u16>,
    pub container_port: u16,
    /// `tcp`, `udp` or `sctp`.
    pub protocol: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunMountKind {
    /// Named volume; made when it does not exist.
    Volume,
    /// Path on the host; must exist.
    Bind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunMount {
    pub kind: RunMountKind,
    /// Volume name or host path.
    pub source: String,
    /// Path inside the container.
    pub target: String,
    #[serde(default)]
    pub read_only: bool,
}

/// `POST /containers/create`, then a start.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ContainerRun {
    pub image: String,
    /// `None`: the daemon makes one up.
    pub name: Option<String>,
    /// Replaces the image's `ENTRYPOINT` when not empty.
    pub entrypoint: Vec<String>,
    /// Replaces the image's `CMD` when not empty.
    pub command: Vec<String>,
    /// `KEY=value`. May hold secrets: never logged.
    pub env: Vec<String>,
    pub ports: Vec<PortPublish>,
    pub mounts: Vec<RunMount>,
    /// `None`: `bridge`.
    pub network: Option<String>,
    pub restart: RestartPolicy,
    /// Bytes.
    pub memory: Option<u64>,
    pub cpus: Option<f64>,
    /// `user[:group]`.
    pub user: Option<String>,
    pub working_dir: Option<String>,
    pub labels: BTreeMap<String, String>,
    /// `-it`: a terminal and an open stdin, so a shell keeps running.
    pub interactive: bool,
    /// `--rm`.
    pub auto_remove: bool,
    /// Pull even when the host has the image already.
    pub pull: bool,
}

/// The container `docker run` made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunResult {
    pub id: String,
    pub name: String,
    /// What the daemon had to say about the settings.
    pub warnings: Vec<String>,
}

/// Container names: `[a-zA-Z0-9][a-zA-Z0-9_.-]+`.
pub fn is_valid_container_name(s: &str) -> bool {
    s.len() >= 2 && s.as_bytes()[0].is_ascii_alphanumeric() && crate::is_valid_container_ref(s)
}

impl ContainerRun {
    /// Whether the image is given by id: a local one, that cannot be pulled.
    pub fn image_is_id(&self) -> bool {
        self.image.starts_with("sha256:")
    }

    /// The first field that is not valid, and why.
    pub fn validate(&self) -> Result<(), (&'static str, String)> {
        let bad = |field, why: String| Err((field, why));
        if !crate::is_valid_image_ref(&self.image) {
            return bad("image", format!("invalid image reference {:?}", self.image));
        }
        if let Some(n) = &self.name
            && !is_valid_container_name(n)
        {
            return bad("name", format!("invalid container name {n:?}"));
        }
        for e in &self.env {
            let key = e.split_once('=').map_or("", |(k, _)| k);
            // The value stays out of the message: it may be a secret.
            if key.is_empty() || key.contains(char::is_whitespace) || e.contains('\0') {
                return bad("env", "variables are KEY=value".into());
            }
        }
        for p in &self.ports {
            if p.container_port == 0 || p.host_port == Some(0) {
                return bad("ports", "ports go from 1 to 65535".into());
            }
            if !matches!(p.protocol.as_str(), "tcp" | "udp" | "sctp") {
                return bad("ports", format!("unknown protocol {:?}", p.protocol));
            }
            if let Some(ip) = &p.host_ip
                && ip.parse::<IpAddr>().is_err()
            {
                return bad("ports", format!("invalid address {ip:?}"));
            }
        }
        for (i, m) in self.mounts.iter().enumerate() {
            let source_ok = match m.kind {
                RunMountKind::Volume => crate::is_valid_volume_name(&m.source),
                RunMountKind::Bind => crate::is_clean_absolute_path(&m.source),
            };
            if !source_ok {
                return bad("mounts", format!("invalid source {:?}", m.source));
            }
            if m.target == "/" || !crate::is_clean_absolute_path(&m.target) {
                return bad("mounts", format!("invalid container path {:?}", m.target));
            }
            if self.mounts[..i].iter().any(|o| o.target == m.target) {
                return bad("mounts", format!("{} is mounted twice", m.target));
            }
        }
        if let Some(n) = &self.network
            && !crate::is_valid_network_ref(n)
        {
            return bad("network", format!("invalid network name {n:?}"));
        }
        if self
            .memory
            .is_some_and(|m| m < MIN_MEMORY || m > i64::MAX as u64)
        {
            return bad("memory", "the memory limit is at least 6 MB".into());
        }
        if self
            .cpus
            .is_some_and(|c| !c.is_finite() || !(0.01..=4096.0).contains(&c))
        {
            return bad("cpus", "invalid number of CPUs".into());
        }
        if let Some(u) = &self.user
            && !crate::exec::is_valid_exec_user(u)
        {
            return bad("user", format!("invalid user {u:?}"));
        }
        if let Some(d) = &self.working_dir
            && !crate::is_clean_absolute_path(d)
        {
            return bad("workingDir", format!("invalid path {d:?}"));
        }
        if self.labels.keys().any(|k| k.trim().is_empty()) {
            return bad("labels", "empty key".into());
        }
        if self.auto_remove && self.restart != RestartPolicy::No {
            return bad(
                "autoRemove",
                "a container removed when it stops cannot restart".into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> ContainerRun {
        ContainerRun {
            image: "nginx:1.27".into(),
            ..Default::default()
        }
    }

    fn port(ip: Option<&str>, host: Option<u16>, container: u16, proto: &str) -> PortPublish {
        PortPublish {
            host_ip: ip.map(Into::into),
            host_port: host,
            container_port: container,
            protocol: proto.into(),
        }
    }

    fn mount(kind: RunMountKind, source: &str, target: &str) -> RunMount {
        RunMount {
            kind,
            source: source.into(),
            target: target.into(),
            read_only: false,
        }
    }

    #[test]
    fn accepts_a_full_spec() {
        let spec = ContainerRun {
            name: Some("web-1".into()),
            env: vec!["A=1".into(), "EMPTY=".into(), "URL=a=b c".into()],
            ports: vec![
                port(None, Some(8080), 80, "tcp"),
                port(Some("::1"), None, 53, "udp"),
            ],
            mounts: vec![
                mount(RunMountKind::Volume, "data", "/data"),
                mount(RunMountKind::Bind, "/srv/my conf", "/etc/app"),
            ],
            network: Some("proxy".into()),
            restart: RestartPolicy::UnlessStopped,
            memory: Some(512 << 20),
            cpus: Some(0.5),
            user: Some("1000:1000".into()),
            working_dir: Some("/app".into()),
            ..base()
        };
        assert_eq!(spec.validate(), Ok(()));
        assert_eq!(base().validate(), Ok(()));
    }

    #[test]
    fn names_the_bad_field() {
        let field = |spec: ContainerRun| spec.validate().unwrap_err().0;
        assert_eq!(field(ContainerRun::default()), "image");
        for name in ["x", "-web", "a/b"] {
            let name = Some(name.to_owned());
            assert_eq!(field(ContainerRun { name, ..base() }), "name");
        }
        for env in ["A", "=x", "A B=1"] {
            let env = vec![env.to_owned()];
            assert_eq!(field(ContainerRun { env, ..base() }), "env");
        }
        for p in [
            port(None, None, 0, "tcp"),
            port(None, Some(0), 80, "tcp"),
            port(None, None, 80, "icmp"),
            port(Some("localhost"), None, 80, "tcp"),
        ] {
            let ports = vec![p];
            assert_eq!(field(ContainerRun { ports, ..base() }), "ports");
        }
        for m in [
            mount(RunMountKind::Volume, "/srv", "/data"),
            mount(RunMountKind::Bind, "srv", "/data"),
            mount(RunMountKind::Bind, "/srv/../etc", "/data"),
            mount(RunMountKind::Volume, "data", "data"),
            mount(RunMountKind::Volume, "data", "/"),
        ] {
            let mounts = vec![m];
            assert_eq!(field(ContainerRun { mounts, ..base() }), "mounts");
        }
        let twice = vec![
            mount(RunMountKind::Volume, "aa", "/data"),
            mount(RunMountKind::Volume, "bb", "/data"),
        ];
        assert_eq!(
            field(ContainerRun {
                mounts: twice,
                ..base()
            }),
            "mounts"
        );
        let memory = Some(1024);
        assert_eq!(field(ContainerRun { memory, ..base() }), "memory");
        for cpus in [0.0, -1.0, f64::NAN] {
            let cpus = Some(cpus);
            assert_eq!(field(ContainerRun { cpus, ..base() }), "cpus");
        }
        let spec = ContainerRun {
            auto_remove: true,
            restart: RestartPolicy::Always,
            ..base()
        };
        assert_eq!(field(spec), "autoRemove");
    }

    #[test]
    fn a_bad_variable_does_not_leak_its_value() {
        let env = vec!["DB PASS=hunter2".to_owned()];
        let (_, why) = ContainerRun { env, ..base() }.validate().unwrap_err();
        assert!(!why.contains("hunter2"));
    }
}

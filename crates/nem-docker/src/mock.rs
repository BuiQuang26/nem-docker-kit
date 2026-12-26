//! Sample Docker host behind the demo servers. Actions change its state,
//! so the Containers screen can be tried without a real daemon.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use nem_core::{
    BACKUP_DIR, ComposeAction, ComposeCheck, ComposeFile, ComposeFileKind, ComposeProject,
    ComposeRef, ComposeRun, ComposeSave, ComposeSaved, ContainerAction, ContainerDetail,
    ContainerNetwork, ContainerRun, ContainerState, ContainerStats, ContainerSummary, DirListing,
    DiskPart, DiskUsage, DockerEvent, EventStoreState, EventStoreStatus, EventsPage, EventsQuery,
    FileContent, FsUsage, HostStats, ImageDetail, ImageLayer, ImageSummary, ImagesRemoved,
    IpamPool, LogLine, LogStream, LogsQuery, NetworkAttachment, NetworkConnect, NetworkCreate,
    NetworkDetail, NetworkEndpoint, NetworkFields, NetworkSummary, NetworksRemoved, PortMapping,
    PullResult, RunMountKind, RunResult, ServerInfo, StatsSnapshot, VolumeCreate, VolumeDetail,
    VolumeMount, VolumeSummary, VolumeUsage, VolumesRemoved,
};

use tokio::io::AsyncWrite;

use crate::RegistryAuth;
use crate::mock_files::MockFiles;
use crate::{
    ALL_EVENT_KINDS, ComposeApi, ComposeError, DockerApi, DockerError, IMPORTANT_EVENTS,
    MAX_EVENT_WINDOW_SECS, MAX_EVENTS, MAX_LOG_LINES, Upload, check_compose_target,
    check_container_ref, check_image_ref, check_network_ref, check_run_spec, check_volume_name,
    is_noisy_event, is_overview_event, stored_page,
};

const MB: u64 = 1024 * 1024;
const GB: u64 = 1024 * MB;
const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

#[derive(Debug, Clone)]
pub struct MockDocker {
    info: ServerInfo,
    /// Shared by clones: a demo server keeps its state across reconnects.
    containers: Arc<Mutex<Vec<ContainerSummary>>>,
    images: Arc<Mutex<Vec<ImageSummary>>>,
    volumes: Arc<Mutex<Vec<MockVolume>>>,
    networks: Arc<Mutex<Vec<MockNetwork>>>,
    compose: Arc<Mutex<MockCompose>>,
    /// How the containers `run_container` made were asked for, by id.
    runs: Arc<Mutex<BTreeMap<String, ContainerRun>>>,
    files: MockFiles,
    disk: DiskUsage,
    events: Arc<Mutex<Vec<DockerEvent>>>,
    /// Installed or not; `None` when even the volume is not there.
    event_store: Arc<Mutex<Option<bool>>>,
    host: HostStats,
}

impl MockDocker {
    pub fn new(info: ServerInfo, containers: Vec<ContainerSummary>) -> Self {
        let images = containers
            .iter()
            .map(|c| c.image.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|tag| image(&tag, 120 * MB))
            .collect();
        Self {
            host: HostStats {
                cpu_percent: Some(3.0),
                mem_total: Some(info.mem_total),
                mem_used: Some(info.mem_total / 4),
                disk: None,
            },
            info,
            containers: Arc::new(Mutex::new(containers)),
            images: Arc::new(Mutex::new(images)),
            volumes: Arc::new(Mutex::new(Vec::new())),
            networks: Arc::new(Mutex::new(MockNetwork::predefined())),
            compose: Arc::new(Mutex::new(MockCompose::default())),
            runs: Arc::new(Mutex::new(BTreeMap::new())),
            files: MockFiles::default(),
            disk: DiskUsage::default(),
            events: Arc::new(Mutex::new(Vec::new())),
            event_store: Arc::default(),
        }
    }

    fn record_event(
        &self,
        kind: &str,
        action: &str,
        actor_id: impl Into<String>,
        name: impl Into<String>,
        exit_code: Option<i32>,
        attributes: BTreeMap<String, String>,
    ) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0);
        let time = nanos / 1_000_000_000;
        let ev = DockerEvent {
            time,
            time_nano: Some(nanos.to_string()),
            kind: kind.into(),
            action: action.into(),
            actor_id: actor_id.into(),
            name: name.into(),
            exit_code,
            attributes,
        };
        let mut events = self.events.lock().unwrap();
        events.insert(0, ev);
        if events.len() > MAX_EVENTS {
            events.truncate(MAX_EVENTS);
        }
    }

    /// CPU / memory of the host, as `/proc` would report them.
    pub fn host_stats(&self) -> HostStats {
        self.host.clone()
    }

    /// A busy production API host (matches the UI design).
    pub fn sample_api_host() -> Self {
        let now = now();
        let c = |name: &str,
                 image: &str,
                 state: ContainerState,
                 status: &str,
                 age: i64,
                 ports: &[(u16, Option<u16>)],
                 compose: Option<(&str, &str, &str)>,
                 stats: Option<(f64, u64, u64)>| {
            let mut labels = BTreeMap::new();
            if let Some((project, service, dir)) = compose {
                labels.insert(ComposeRef::PROJECT_LABEL.to_owned(), project.to_owned());
                labels.insert(ComposeRef::SERVICE_LABEL.to_owned(), service.to_owned());
                labels.insert(ComposeRef::WORKING_DIR_LABEL.to_owned(), dir.to_owned());
                let file = if project == "shop-api" {
                    "docker-compose.yml"
                } else {
                    "compose.yml"
                };
                labels.insert(
                    ComposeRef::CONFIG_FILES_LABEL.to_owned(),
                    format!("{dir}/{file}"),
                );
            }
            ContainerSummary {
                id: fake_id(name),
                name: name.to_owned(),
                image: image.to_owned(),
                image_id: image_id(image),
                state,
                status: status.to_owned(),
                exit_code: nem_core::container::exit_code_from_status(status),
                created: now - age,
                ports: ports
                    .iter()
                    .map(|&(private_port, public_port)| PortMapping {
                        ip: public_port.map(|_| "0.0.0.0".to_owned()),
                        private_port,
                        public_port,
                        protocol: "tcp".to_owned(),
                    })
                    .collect(),
                compose: ComposeRef::from_labels(&labels),
                stats: stats.map(|(cpu_percent, used, limit)| StatsSnapshot {
                    cpu_percent,
                    mem_used_bytes: used * MB,
                    mem_limit_bytes: limit * MB,
                }),
                volumes: Vec::new(),
                networks: Vec::new(),
            }
        };

        let shop = |svc| Some(("shop-api", svc, "/srv/shop-api"));
        let mon = |svc| Some(("monitoring", svc, "/opt/monitoring"));
        use ContainerState::*;
        let mut containers = vec![
            c(
                "shop-api-api-1",
                "ghcr.io/nem/shop-api:1.8.2",
                Running,
                "Up 3 days",
                3 * DAY,
                &[(80, Some(8080))],
                shop("api"),
                Some((12.4, 318, 1024)),
            ),
            c(
                "shop-api-worker-1",
                "ghcr.io/nem/shop-api:1.8.2",
                Running,
                "Up 3 days",
                3 * DAY,
                &[],
                shop("worker"),
                Some((41.0, 512, 1024)),
            ),
            c(
                "shop-api-redis-1",
                "redis:7.4-alpine",
                Running,
                "Up 12 days",
                12 * DAY,
                &[(6379, None)],
                shop("redis"),
                Some((0.8, 24, 16384)),
            ),
            c(
                "shop-api-nginx-1",
                "nginx:1.27",
                Restarting,
                "Restarting (1) 8 seconds ago",
                3 * DAY,
                &[(80, Some(80)), (443, Some(443))],
                shop("nginx"),
                None,
            ),
            c(
                "monitoring-prometheus-1",
                "prom/prometheus:v2.54",
                Running,
                "Up 3 weeks",
                21 * DAY,
                &[(9090, Some(9090))],
                mon("prometheus"),
                Some((3.1, 410, 16384)),
            ),
            c(
                "monitoring-grafana-1",
                "grafana/grafana:11.2",
                Running,
                "Up 3 weeks",
                21 * DAY,
                &[(3000, Some(3000))],
                mon("grafana"),
                Some((1.2, 96, 16384)),
            ),
            c(
                "backup-nightly",
                "restic/restic:0.17",
                Exited,
                "Exited (1) 6 hours ago",
                30 * DAY,
                &[],
                None,
                None,
            ),
        ];

        // Volumes, as `docker volume ls` would list them on such a host.
        let anon = |n: &str| fake_id(&format!("anon-{n}"));
        type Mounts<'a> = &'a [(&'a str, &'a str, bool)];
        let mounts: &[(&str, Mounts)] = &[
            (
                "shop-api-api-1",
                &[("shop-api_uploads", "/app/uploads", false)],
            ),
            (
                "shop-api-worker-1",
                &[("shop-api_uploads", "/app/uploads", true)],
            ),
            (
                "shop-api-redis-1",
                &[("shop-api_redis-data", "/data", false)],
            ),
            (
                "shop-api-nginx-1",
                &[("anon-nginx", "/var/cache/nginx", false)],
            ),
            (
                "monitoring-prometheus-1",
                &[("monitoring_prometheus-data", "/prometheus", false)],
            ),
            (
                "monitoring-grafana-1",
                &[("monitoring_grafana-data", "/var/lib/grafana", false)],
            ),
            (
                "backup-nightly",
                &[("restic-cache", "/root/.cache/restic", false)],
            ),
        ];
        for (name, list) in mounts {
            if let Some(c) = containers.iter_mut().find(|c| c.name == *name) {
                c.volumes = list
                    .iter()
                    .map(|&(v, destination, read_only)| VolumeMount {
                        name: v.strip_prefix("anon-").map_or(v.to_owned(), anon),
                        destination: destination.to_owned(),
                        read_only,
                    })
                    .collect();
            }
        }
        let volumes = vec![
            MockVolume::named("shop-api_uploads", Some("shop-api"), 3_270 * MB, 40 * DAY),
            MockVolume::named("shop-api_redis-data", Some("shop-api"), 182 * MB, 40 * DAY),
            MockVolume::named(
                "monitoring_prometheus-data",
                Some("monitoring"),
                8_610 * MB,
                90 * DAY,
            ),
            MockVolume::named(
                "monitoring_grafana-data",
                Some("monitoring"),
                96 * MB,
                90 * DAY,
            ),
            MockVolume::named("restic-cache", None, 1_140 * MB, 60 * DAY),
            MockVolume::named("pgdata-old", None, 2_150 * MB, 120 * DAY),
            MockVolume::anonymous(&anon("nginx"), 12 * MB, 3 * DAY),
            MockVolume::anonymous(&anon("build-1"), 640 * MB, 25 * DAY),
            MockVolume::anonymous(&anon("build-2"), 4 * MB, 25 * DAY),
        ];

        // Networks: compose defaults, a shared proxy network, one only a
        // stopped container uses, and two nothing uses.
        let mut networks = MockNetwork::predefined();
        networks.extend([
            MockNetwork::new(
                "shop-api_default",
                "172.20.0.0/16",
                Some("shop-api"),
                40 * DAY,
            ),
            MockNetwork::new(
                "monitoring_default",
                "172.21.0.0/16",
                Some("monitoring"),
                90 * DAY,
            ),
            MockNetwork::new("proxy", "10.10.0.0/24", None, 100 * DAY)
                .attachable()
                .label("team", "platform"),
            MockNetwork::new("backup-net", "172.22.0.0/16", None, 60 * DAY),
            MockNetwork::new("legacy-net", "10.99.0.0/24", None, 200 * DAY).internal(),
            MockNetwork::new(
                "ci-runner_default",
                "172.23.0.0/16",
                Some("ci-runner"),
                45 * DAY,
            ),
        ]);
        let attach: &[(&str, &[&str])] = &[
            ("shop-api-api-1", &["shop-api_default"]),
            ("shop-api-worker-1", &["shop-api_default"]),
            ("shop-api-redis-1", &["shop-api_default"]),
            ("shop-api-nginx-1", &["shop-api_default", "proxy"]),
            ("monitoring-prometheus-1", &["monitoring_default"]),
            ("monitoring-grafana-1", &["monitoring_default", "proxy"]),
            ("backup-nightly", &["backup-net"]),
        ];
        for (name, nets) in attach {
            for net in *nets {
                let n = networks.iter().find(|n| n.network.name == *net).unwrap();
                let c = containers.iter_mut().find(|c| c.name == *name).unwrap();
                attach_to(c, n, &[]);
            }
        }

        let info = ServerInfo {
            docker_version: "27.3.1".into(),
            api_version: "1.47".into(),
            os: "Ubuntu 24.04".into(),
            compose_version: Some("2.29.7".into()),
            containers_total: containers.len() as u32,
            containers_running: containers.iter().filter(|c| c.state.is_running()).count() as u32,
            images: 18,
            ncpu: 8,
            mem_total: 16 * GB,
            docker_root_dir: "/var/lib/docker".into(),
        };

        let mut images = vec![
            image("ghcr.io/nem/shop-api:1.8.2", 412 * MB),
            image("ghcr.io/nem/shop-api:1.8.1", 409 * MB),
            image("redis:7.4-alpine", 41 * MB),
            image("nginx:1.27", 192 * MB),
            image("prom/prometheus:v2.54", 285 * MB),
            image("grafana/grafana:11.2", 468 * MB),
            image("restic/restic:0.17", 38 * MB),
            image("postgres:16", 431 * MB),
            image("node:20-alpine", 135 * MB),
            image("traefik:v3.1", 172 * MB),
            image("n8nio/n8n:1.62", 1_210 * MB),
            image("alpine:3.20", 8 * MB),
            image("busybox:1.36", 4 * MB),
        ];
        // Two tags on one image, like `latest` next to a version.
        images[11].tags.push("alpine:latest".into());
        for i in 0..5 {
            images.push(image(&format!("<none>:<none>#{i}"), (300 + 40 * i) * MB));
        }

        let mut host = Self::new(info, containers);
        *host.image_list() = images;
        *host.volume_list() = volumes;
        *host.network_list() = networks;
        host.compose_store().files = BTreeMap::from(
            [
                ("/srv/shop-api/docker-compose.yml", SHOP_API_COMPOSE),
                ("/srv/shop-api/.env", SHOP_API_ENV),
                ("/opt/monitoring/compose.yml", MONITORING_COMPOSE),
            ]
            .map(|(p, c)| (p.to_owned(), c.to_owned())),
        );
        host.disk = DiskUsage {
            images: DiskPart {
                count: 18,
                size: 6_660 * MB,
                reclaimable: 2_300 * MB,
            },
            containers: DiskPart {
                count: 7,
                size: 1_180 * MB,
                reclaimable: 120 * MB,
            },
            volumes: DiskPart {
                count: 9,
                size: 15_140 * MB,
                reclaimable: 0,
            },
            build_cache: DiskPart {
                count: 64,
                size: 3_650 * MB,
                reclaimable: 3_650 * MB,
            },
        };
        let ev = |ago: i64,
                  kind: &str,
                  action: &str,
                  actor_id: String,
                  name: &str,
                  exit_code: Option<i32>,
                  attrs: &[(&str, &str)]| {
            let t = now - ago;
            let mut attributes: BTreeMap<String, String> = attrs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            if let Some(code) = exit_code {
                attributes.insert("exitCode".into(), code.to_string());
            }
            DockerEvent {
                time: t,
                time_nano: Some((t * 1_000_000_000).to_string()),
                kind: kind.into(),
                action: action.into(),
                actor_id,
                name: name.into(),
                exit_code,
                attributes,
            }
        };
        *host.events.lock().unwrap() = vec![
            ev(
                8,
                "container",
                "restart",
                fake_id("shop-api-nginx-1"),
                "shop-api-nginx-1",
                None,
                &[
                    ("image", "nginx:1.27"),
                    ("com.docker.compose.project", "shop-api"),
                    ("com.docker.compose.service", "nginx"),
                ],
            ),
            ev(
                70,
                "container",
                "die",
                fake_id("shop-api-nginx-1"),
                "shop-api-nginx-1",
                Some(1),
                &[
                    ("image", "nginx:1.27"),
                    ("com.docker.compose.project", "shop-api"),
                    ("com.docker.compose.service", "nginx"),
                ],
            ),
            ev(
                72,
                "container",
                "health_status: unhealthy",
                fake_id("shop-api-nginx-1"),
                "shop-api-nginx-1",
                None,
                &[
                    ("image", "nginx:1.27"),
                    ("com.docker.compose.project", "shop-api"),
                    ("com.docker.compose.service", "nginx"),
                ],
            ),
            ev(
                23 * 60,
                "image",
                "pull",
                "nginx:1.27".into(),
                "nginx:1.27",
                None,
                &[],
            ),
            ev(
                45 * 60,
                "network",
                "connect",
                fake_id("net:shop-api_default"),
                "shop-api_default",
                None,
                &[("container", "shop-api-worker-1"), ("type", "bridge")],
            ),
            ev(
                2 * HOUR,
                "volume",
                "mount",
                "shop-api_pgdata".into(),
                "shop-api_pgdata",
                None,
                &[
                    ("container", "shop-api-postgres-1"),
                    ("destination", "/var/lib/postgresql/data"),
                    ("read/write", "true"),
                ],
            ),
            ev(
                6 * HOUR,
                "container",
                "die",
                fake_id("backup-nightly"),
                "backup-nightly",
                Some(1),
                &[("image", "alpine:3.20")],
            ),
            ev(
                8 * HOUR,
                "container",
                "oom",
                fake_id("shop-api-worker-1"),
                "shop-api-worker-1",
                None,
                &[
                    ("image", "ghcr.io/nem/shop-api:2.4.1"),
                    ("com.docker.compose.project", "shop-api"),
                    ("com.docker.compose.service", "worker"),
                ],
            ),
            ev(
                DAY + HOUR,
                "container",
                "start",
                fake_id("monitoring-grafana-1"),
                "monitoring-grafana-1",
                None,
                &[
                    ("image", "grafana/grafana:11.1"),
                    ("com.docker.compose.project", "monitoring"),
                    ("com.docker.compose.service", "grafana"),
                ],
            ),
            ev(
                DAY + 2 * HOUR,
                "daemon",
                "reload",
                "dockerd".into(),
                "dockerd",
                None,
                &[("max-concurrent-downloads", "3")],
            ),
        ];
        host.host = HostStats {
            cpu_percent: Some(34.0),
            mem_total: Some(16 * GB),
            mem_used: Some(9_800 * MB),
            disk: Some(FsUsage {
                path: "/var/lib/docker".into(),
                mount: "/".into(),
                total: 200 * GB,
                used: 71 * GB,
            }),
        };
        host
    }

    /// A small host with a couple of containers.
    pub fn sample_small_host(prefix: &str) -> Self {
        let now = now();
        let containers = vec![ContainerSummary {
            id: fake_id(prefix),
            name: format!("{prefix}-app-1"),
            image: "nginx:1.27".into(),
            image_id: image_id("nginx:1.27"),
            state: ContainerState::Running,
            status: "Up 2 days".into(),
            exit_code: None,
            created: now - 2 * DAY,
            ports: vec![PortMapping {
                ip: Some("0.0.0.0".into()),
                private_port: 80,
                public_port: Some(80),
                protocol: "tcp".into(),
            }],
            compose: None,
            stats: Some(StatsSnapshot {
                cpu_percent: 0.4,
                mem_used_bytes: 18 * MB,
                mem_limit_bytes: 4096 * MB,
            }),
            volumes: vec![VolumeMount {
                name: format!("{prefix}_html"),
                destination: "/usr/share/nginx/html".into(),
                read_only: true,
            }],
            networks: Vec::new(),
        }];
        let info = ServerInfo {
            docker_version: "26.1.4".into(),
            api_version: "1.45".into(),
            os: "Debian 12".into(),
            compose_version: Some("2.27.1".into()),
            containers_total: 1,
            containers_running: 1,
            images: 1,
            ncpu: 2,
            mem_total: 4 * GB,
            docker_root_dir: "/var/lib/docker".into(),
        };
        let mut containers = containers;
        let bridge = MockNetwork::predefined().remove(0);
        attach_to(&mut containers[0], &bridge, &[]);
        let host = Self::new(info, containers);
        *host.volume_list() = vec![MockVolume::named(
            &format!("{prefix}_html"),
            None,
            24 * MB,
            30 * DAY,
        )];
        host
    }
}

/// A sample volume and what `docker system df -v` would say it holds.
#[derive(Debug, Clone)]
struct MockVolume {
    volume: VolumeSummary,
    options: BTreeMap<String, String>,
    size: u64,
}

impl MockVolume {
    fn new(name: &str, labels: BTreeMap<String, String>, size: u64, age: i64) -> Self {
        Self {
            volume: VolumeSummary::new(
                name.to_owned(),
                "local".into(),
                format!("/var/lib/docker/volumes/{name}/_data"),
                now() - age,
                "local".into(),
                labels,
            ),
            options: BTreeMap::new(),
            size,
        }
    }

    fn named(name: &str, project: Option<&str>, size: u64, age: i64) -> Self {
        let mut labels = BTreeMap::new();
        if let Some(p) = project {
            labels.insert(ComposeRef::PROJECT_LABEL.to_owned(), p.to_owned());
            let short = name.strip_prefix(&format!("{p}_")).unwrap_or(name);
            labels.insert("com.docker.compose.volume".to_owned(), short.to_owned());
        }
        Self::new(name, labels, size, age)
    }

    fn anonymous(name: &str, size: u64, age: i64) -> Self {
        let mut labels = BTreeMap::new();
        labels.insert(nem_core::volume::ANONYMOUS_LABEL.to_owned(), String::new());
        Self::new(name, labels, size, age)
    }

    fn detail(&self) -> VolumeDetail {
        let v = &self.volume;
        VolumeDetail {
            volume: v.clone(),
            options: self.options.clone(),
            raw: format!(
                "{{\n  \"Name\": \"{}\",\n  \"Driver\": \"{}\",\n  \"Mountpoint\": \"{}\",\n  \"Labels\": {:?},\n  \"Options\": {:?},\n  \"Note\": \"sample data\"\n}}",
                v.name, v.driver, v.mountpoint, v.labels, self.options
            ),
        }
    }
}

/// A sample network.
#[derive(Debug, Clone)]
struct MockNetwork {
    network: NetworkSummary,
    options: BTreeMap<String, String>,
}

impl MockNetwork {
    fn from_fields(f: NetworkFields) -> Self {
        let mut options = BTreeMap::new();
        if f.driver == "bridge" {
            let bridge = if f.name == "bridge" {
                "docker0".to_owned()
            } else {
                format!("br-{}", &f.id[..12])
            };
            options.insert("com.docker.network.bridge.name".to_owned(), bridge);
        }
        Self {
            network: NetworkSummary::new(f),
            options,
        }
    }

    /// `bridge`, `host` and `none`, as every daemon has them.
    fn predefined() -> Vec<Self> {
        let started = now() - 30 * DAY;
        let base = |name: &str, driver: &str| NetworkFields {
            id: fake_id(&format!("net-{name}")),
            name: name.to_owned(),
            driver: driver.to_owned(),
            scope: "local".into(),
            created: started,
            ..Default::default()
        };
        vec![
            Self::from_fields(NetworkFields {
                pools: vec![pool("172.17.0.0/16")],
                ..base("bridge", "bridge")
            }),
            Self::from_fields(base("host", "host")),
            Self::from_fields(base("none", "null")),
        ]
    }

    /// A user-made bridge network.
    fn new(name: &str, subnet: &str, project: Option<&str>, age: i64) -> Self {
        let mut labels = BTreeMap::new();
        if let Some(p) = project {
            labels.insert(ComposeRef::PROJECT_LABEL.to_owned(), p.to_owned());
            let short = name.strip_prefix(&format!("{p}_")).unwrap_or(name);
            labels.insert("com.docker.compose.network".to_owned(), short.to_owned());
        }
        Self::from_fields(NetworkFields {
            id: fake_id(&format!("net-{name}")),
            name: name.to_owned(),
            driver: "bridge".into(),
            scope: "local".into(),
            created: now() - age,
            pools: vec![pool(subnet)],
            labels,
            ..Default::default()
        })
    }

    fn internal(mut self) -> Self {
        self.network.internal = true;
        self
    }

    fn attachable(mut self) -> Self {
        self.network.attachable = true;
        self
    }

    fn label(mut self, k: &str, v: &str) -> Self {
        self.network.labels.insert(k.to_owned(), v.to_owned());
        self
    }

    fn subnet(&self) -> Option<(std::net::Ipv4Addr, u8)> {
        let s = self.network.pools.first()?.subnet.as_deref()?;
        match nem_core::parse_cidr(s)? {
            (std::net::IpAddr::V4(a), p) => Some((a, p)),
            _ => None,
        }
    }

    fn gateway(&self) -> Option<String> {
        self.network.pools.first()?.gateway.clone()
    }

    fn detail(&self, users: &[ContainerSummary]) -> NetworkDetail {
        let n = &self.network;
        let prefix = self.subnet().map_or(16, |(_, p)| p);
        let endpoints = users
            .iter()
            .filter(|c| is_active(c.state))
            .filter_map(|c| {
                let link = c.networks.iter().find(|l| l.network_id == n.id)?;
                let ip = link.ip.clone()?;
                let mac = ip
                    .split('.')
                    .filter_map(|o| o.parse::<u8>().ok())
                    .map(|o| format!("{o:02x}"))
                    .collect::<Vec<_>>()
                    .join(":");
                Some(NetworkEndpoint {
                    container_id: c.id.clone(),
                    name: c.name.clone(),
                    ipv4: Some(format!("{ip}/{prefix}")),
                    ipv6: None,
                    mac: Some(format!("02:42:{mac}")),
                })
            })
            .collect();
        NetworkDetail {
            network: n.clone(),
            ipam_driver: "default".into(),
            options: self.options.clone(),
            endpoints,
            raw: format!(
                "{{\n  \"Name\": \"{}\",\n  \"Id\": \"{}\",\n  \"Driver\": \"{}\",\n  \"Scope\": \"{}\",\n  \"Internal\": {},\n  \"IPAM\": {:?},\n  \"Labels\": {:?},\n  \"Note\": \"sample data\"\n}}",
                n.name, n.id, n.driver, n.scope, n.internal, n.pools, n.labels
            ),
        }
    }
}

/// An address pool with the first address as gateway.
fn pool(subnet: &str) -> IpamPool {
    let gateway = match nem_core::parse_cidr(subnet) {
        Some((std::net::IpAddr::V4(a), _)) => {
            Some(std::net::Ipv4Addr::from(u32::from(a) + 1).to_string())
        }
        _ => None,
    };
    IpamPool {
        subnet: Some(subnet.to_owned()),
        gateway,
        ip_range: None,
    }
}

/// Running, paused or between restarts: holds an endpoint on its networks.
fn is_active(state: ContainerState) -> bool {
    matches!(
        state,
        ContainerState::Running | ContainerState::Paused | ContainerState::Restarting
    )
}

/// Attaches `c` to `n` with the next free address of its subnet.
fn attach_to(c: &mut ContainerSummary, n: &MockNetwork, taken: &[String]) {
    let ip = n.subnet().and_then(|(base, _)| {
        (2..250u32)
            .map(|k| std::net::Ipv4Addr::from(u32::from(base) + k).to_string())
            .find(|ip| !taken.contains(ip))
    });
    c.networks.push(ContainerNetwork {
        name: n.network.name.clone(),
        network_id: n.network.id.clone(),
        ip,
    });
}

impl MockDocker {
    pub fn container_count(&self) -> u32 {
        self.list().len() as u32
    }

    fn list(&self) -> std::sync::MutexGuard<'_, Vec<ContainerSummary>> {
        self.containers.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn image_list(&self) -> std::sync::MutexGuard<'_, Vec<ImageSummary>> {
        self.images.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn volume_list(&self) -> std::sync::MutexGuard<'_, Vec<MockVolume>> {
        self.volumes.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn network_list(&self) -> std::sync::MutexGuard<'_, Vec<MockNetwork>> {
        self.networks.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn compose_store(&self) -> std::sync::MutexGuard<'_, MockCompose> {
        self.compose.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The network named, or id-prefixed by, `network`.
    fn find_network(&self, network: &str) -> Result<MockNetwork, DockerError> {
        check_network_ref(network)?;
        let list = self.network_list();
        list.iter()
            .find(|n| n.network.name == network || n.network.id == network)
            .or_else(|| list.iter().find(|n| n.network.id.starts_with(network)))
            .cloned()
            .ok_or_else(|| DockerError::Api {
                status: 404,
                message: format!("network {network} not found"),
            })
    }

    /// Containers, running or not, attached to network `id`.
    fn network_users(&self, id: &str) -> Vec<ContainerSummary> {
        self.list()
            .iter()
            .filter(|c| c.networks.iter().any(|n| n.network_id == id))
            .cloned()
            .collect()
    }

    fn find_volume(&self, name: &str) -> Result<MockVolume, DockerError> {
        check_volume_name(name)?;
        self.volume_list()
            .iter()
            .find(|v| v.volume.name == name)
            .cloned()
            .ok_or_else(|| DockerError::Api {
                status: 404,
                message: format!("get {name}: no such volume"),
            })
    }

    /// Containers, running or not, that mount volume `name`.
    fn volume_users(&self, name: &str) -> Vec<ContainerSummary> {
        self.list()
            .iter()
            .filter(|c| c.volumes.iter().any(|m| m.name == name))
            .cloned()
            .collect()
    }

    /// The image a tag, an id or an id prefix names, like the Docker CLI.
    fn find_image(&self, reference: &str) -> Result<ImageSummary, DockerError> {
        check_image_ref(reference)?;
        let short = reference.strip_prefix("sha256:").unwrap_or(reference);
        let tag = nem_core::with_default_tag(reference);
        self.image_list()
            .iter()
            .find(|i| {
                i.tags.iter().any(|t| *t == tag || t == reference)
                    || i.id == reference
                    || (short.len() >= 4 && i.id["sha256:".len()..].starts_with(short))
            })
            .cloned()
            .ok_or_else(|| DockerError::Api {
                status: 404,
                message: format!("No such image: {reference}"),
            })
    }

    /// Containers created from image `id`.
    fn users_of(&self, id: &str) -> Vec<ContainerSummary> {
        self.list()
            .iter()
            .filter(|c| c.image_id == id)
            .cloned()
            .collect()
    }

    /// The container named or id-prefixed by `id`, like the Docker CLI.
    fn find(&self, id: &str) -> Result<ContainerSummary, DockerError> {
        check_container_ref(id)?;
        self.list()
            .iter()
            .find(|c| c.name == id || c.id.starts_with(id))
            .cloned()
            .ok_or_else(|| no_such_container(id))
    }
}

fn no_such_container(id: &str) -> DockerError {
    DockerError::Api {
        status: 404,
        message: format!("No such container: {id}"),
    }
}

impl DockerApi for MockDocker {
    async fn server_info(&self) -> Result<ServerInfo, DockerError> {
        let list = self.list();
        Ok(ServerInfo {
            containers_total: list.len() as u32,
            containers_running: list.iter().filter(|c| c.state.is_running()).count() as u32,
            images: self.image_list().len() as u32,
            ..self.info.clone()
        })
    }

    async fn list_containers(&self, all: bool) -> Result<Vec<ContainerSummary>, DockerError> {
        Ok(self
            .list()
            .iter()
            .filter(|c| all || c.state.is_running())
            .cloned()
            .map(|mut c| {
                // Addresses are kept for the next start, shown while up.
                if !is_active(c.state) {
                    for n in &mut c.networks {
                        n.ip = None;
                    }
                }
                c
            })
            .collect())
    }

    async fn list_images(&self) -> Result<Vec<ImageSummary>, DockerError> {
        let images = self.image_list().clone();
        Ok(images
            .into_iter()
            .map(|i| ImageSummary {
                containers: Some(self.users_of(&i.id).len() as u32),
                ..i
            })
            .collect())
    }

    async fn disk_usage(&self) -> Result<DiskUsage, DockerError> {
        let mut disk = self.disk;
        let vols = self.volume_list().clone();
        disk.volumes = DiskPart {
            count: vols.len() as u32,
            size: vols.iter().map(|v| v.size).sum(),
            reclaimable: vols
                .iter()
                .filter(|v| self.volume_users(&v.volume.name).is_empty())
                .map(|v| v.size)
                .sum(),
        };
        Ok(disk)
    }

    async fn recent_events(
        &self,
        limit: usize,
        _stored: bool,
    ) -> Result<Vec<DockerEvent>, DockerError> {
        let events = self.events.lock().unwrap();
        Ok(events
            .iter()
            .filter(|e| is_overview_event(e))
            .take(limit)
            .cloned()
            .collect())
    }

    async fn list_events(&self, query: &EventsQuery) -> Result<EventsPage, DockerError> {
        let now = now();
        if query.stored {
            if *self.event_store.lock().unwrap() != Some(true) {
                return Err(DockerError::NoEventStore);
            }
            let events = self.events.lock().unwrap();
            let kept = events
                .iter()
                .filter(|e| IMPORTANT_EVENTS.iter().any(|a| e.action.starts_with(a)))
                .cloned()
                .collect();
            return Ok(stored_page(kept, now, query));
        }
        let since = match query.since {
            Some(s) => s.clamp(now.saturating_sub(MAX_EVENT_WINDOW_SECS), now),
            None => {
                let window = query
                    .window_secs
                    .unwrap_or(3600)
                    .clamp(60, MAX_EVENT_WINDOW_SECS);
                now.saturating_sub(window)
            }
        };
        let allowed_kinds: Vec<&str> = if query.kinds.is_empty() {
            ALL_EVENT_KINDS.to_vec()
        } else {
            query.kinds.iter().map(String::as_str).collect()
        };
        let after_nano = query
            .after_nano
            .as_deref()
            .and_then(|s| s.parse::<i64>().ok());
        let events = self.events.lock().unwrap();
        let mut out: Vec<DockerEvent> = events
            .iter()
            .filter(|e| e.time >= since && e.time <= now)
            .filter(|e| allowed_kinds.contains(&e.kind.as_str()))
            .filter(|e| {
                after_nano.is_none_or(|after| {
                    e.time_nano
                        .as_deref()
                        .and_then(|s| s.parse::<i64>().ok())
                        .map(|n| n > after)
                        .unwrap_or(e.time > since)
                })
            })
            .cloned()
            .collect();
        let mut hidden_noisy = 0;
        if !query.include_noisy {
            let before = out.len();
            out.retain(|e| !is_noisy_event(&e.action));
            hidden_noisy = before - out.len();
        }
        let limit = query.limit.unwrap_or(MAX_EVENTS).clamp(1, MAX_EVENTS);
        let truncated = out.len() > limit;
        out.truncate(limit);
        Ok(EventsPage {
            events: out,
            server_time: now,
            truncated,
            hidden_noisy,
        })
    }

    async fn event_store_status(&self) -> Result<EventStoreStatus, DockerError> {
        let store = *self.event_store.lock().unwrap();
        Ok(EventStoreStatus {
            state: match store {
                Some(true) => EventStoreState::Recording,
                _ => EventStoreState::Missing,
            },
            has_volume: store.is_some(),
            error: None,
        })
    }

    async fn install_event_store(&self) -> Result<EventStoreStatus, DockerError> {
        *self.event_store.lock().unwrap() = Some(true);
        self.event_store_status().await
    }

    async fn remove_event_store(&self, delete_events: bool) -> Result<(), DockerError> {
        let mut store = self.event_store.lock().unwrap();
        *store = store.filter(|_| !delete_events).map(|_| false);
        Ok(())
    }

    async fn container_action(&self, id: &str, action: ContainerAction) -> Result<(), DockerError> {
        let target = self.find(id)?;
        use ContainerState::*;
        let conflict = |what: &str| DockerError::Api {
            status: 409,
            message: format!("Container {} is {what}", target.name),
        };
        match (action, target.state) {
            (ContainerAction::Kill | ContainerAction::Pause, s) if s != Running => {
                return Err(conflict("not running"));
            }
            (ContainerAction::Unpause, s) if s != Paused => return Err(conflict("not paused")),
            (ContainerAction::Start, Paused) => return Err(conflict("paused, unpause it instead")),
            _ => {}
        }
        if matches!(action, ContainerAction::Start | ContainerAction::Restart) {
            let nets = self.network_list();
            if let Some(gone) = target
                .networks
                .iter()
                .find(|l| !nets.iter().any(|n| n.network.id == l.network_id))
            {
                return Err(DockerError::Api {
                    status: 404,
                    message: format!("network {} not found", gone.name),
                });
            }
        }
        let state = action.resulting_state();
        let mut list = self.list();
        if let Some(c) = list.iter_mut().find(|c| c.id == target.id) {
            if c.state == state {
                return Ok(());
            }
            c.state = state;
            c.exit_code = match action {
                ContainerAction::Stop => Some(0),
                ContainerAction::Kill => Some(137),
                _ => None,
            };
            c.status = match (action, state) {
                (ContainerAction::Pause, _) => "Up 1 second (Paused)".into(),
                (_, Running) => "Up 1 second".into(),
                _ => format!("Exited ({}) 1 second ago", c.exit_code.unwrap_or(0)),
            };
            if state == Running && c.stats.is_none() {
                c.stats = Some(StatsSnapshot {
                    cpu_percent: 0.5,
                    mem_used_bytes: 32 * MB,
                    mem_limit_bytes: 1024 * MB,
                });
            }
            if state != Running {
                c.stats = None;
            }
            let mut attrs = BTreeMap::new();
            attrs.insert("image".into(), c.image.clone());
            if let Some(comp) = &c.compose {
                attrs.insert("com.docker.compose.project".into(), comp.project.clone());
                if let Some(svc) = &comp.service {
                    attrs.insert("com.docker.compose.service".into(), svc.clone());
                }
            }
            if let Some(code) = c.exit_code {
                attrs.insert("exitCode".into(), code.to_string());
            }
            let cid = c.id.clone();
            let cname = c.name.clone();
            let code = c.exit_code;
            drop(list);
            self.record_event("container", action.api_name(), cid, cname, code, attrs);
            return Ok(());
        }
        Ok(())
    }

    async fn remove_container(
        &self,
        id: &str,
        force: bool,
        volumes: bool,
    ) -> Result<(), DockerError> {
        let target = self.find(id)?;
        if target.state.is_running() && !force {
            return Err(DockerError::Api {
                status: 409,
                message: format!(
                    "cannot remove container {}: container is running: stop the container before removing or force remove",
                    target.name
                ),
            });
        }
        self.list().retain(|c| c.id != target.id);
        if volumes {
            // Its anonymous volumes go with it; named ones stay.
            let gone: Vec<String> = target.volumes.iter().map(|m| m.name.clone()).collect();
            let unused: Vec<String> = gone
                .into_iter()
                .filter(|n| self.volume_users(n).is_empty())
                .collect();
            self.volume_list()
                .retain(|v| !(v.volume.anonymous && unused.contains(&v.volume.name)));
        }
        Ok(())
    }

    async fn run_container(
        &self,
        spec: &ContainerRun,
        auth: Option<&RegistryAuth>,
    ) -> Result<RunResult, DockerError> {
        check_run_spec(spec)?;
        let refused = |status, message: String| DockerError::Api { status, message };
        if !spec.image_is_id() && (spec.pull || self.find_image(&spec.image).is_err()) {
            self.pull_image(&spec.image, auth).await?;
        }
        let image = self.find_image(&spec.image)?;
        let id = fake_id(&format!("run-{}-{}", now(), self.list().len()));
        let name = spec
            .name
            .clone()
            .unwrap_or_else(|| format!("sample_{}", &id[..6]));
        if let Some(other) = self.list().iter().find(|c| c.name == name) {
            return Err(refused(
                409,
                format!(
                    "Conflict. The container name \"/{name}\" is already in use by container \"{}\". You have to remove (or rename) that container to be able to reuse that name.",
                    other.id
                ),
            ));
        }
        let network = self.find_network(spec.network.as_deref().unwrap_or("bridge"))?;
        let on_host = network.network.driver == "host";

        let mut ports = Vec::new();
        for (i, p) in spec.ports.iter().filter(|_| !on_host).enumerate() {
            let public = p.host_port.unwrap_or(32768 + i as u16);
            let taken = self.list().iter().filter(|c| is_active(c.state)).any(|c| {
                c.ports
                    .iter()
                    .any(|o| o.public_port == Some(public) && o.protocol == p.protocol)
            });
            let ip = p.host_ip.clone().unwrap_or_else(|| "0.0.0.0".into());
            if taken {
                return Err(refused(
                    500,
                    format!(
                        "driver failed programming external connectivity on endpoint {name}: Bind for {ip}:{public} failed: port is already allocated"
                    ),
                ));
            }
            ports.push(PortMapping {
                ip: Some(ip),
                private_port: p.container_port,
                public_port: Some(public),
                protocol: p.protocol.clone(),
            });
        }
        let mut volumes = Vec::new();
        for m in spec
            .mounts
            .iter()
            .filter(|m| m.kind == RunMountKind::Volume)
        {
            self.create_volume(&VolumeCreate {
                name: Some(m.source.clone()),
                ..Default::default()
            })
            .await?;
            volumes.push(VolumeMount {
                name: m.source.clone(),
                destination: m.target.clone(),
                read_only: m.read_only,
            });
        }

        let mut c = ContainerSummary {
            id: id.clone(),
            name: name.clone(),
            image: spec.image.clone(),
            image_id: image.id,
            state: ContainerState::Running,
            status: "Up 1 second".into(),
            exit_code: None,
            created: now(),
            ports,
            compose: ComposeRef::from_labels(&spec.labels),
            stats: Some(StatsSnapshot {
                cpu_percent: 0.5,
                mem_used_bytes: 32 * MB,
                mem_limit_bytes: spec.memory.unwrap_or(self.info.mem_total),
            }),
            volumes,
            networks: Vec::new(),
        };
        let taken: Vec<String> = self
            .network_users(&network.network.id)
            .iter()
            .flat_map(|c| c.networks.iter())
            .filter(|l| l.network_id == network.network.id)
            .filter_map(|l| l.ip.clone())
            .collect();
        attach_to(&mut c, &network, &taken);
        self.list().push(c);
        self.runs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone(), spec.clone());
        let attrs = BTreeMap::from([("image".to_owned(), spec.image.clone())]);
        for action in ["create", "start"] {
            self.record_event("container", action, &id, &name, None, attrs.clone());
        }
        Ok(RunResult {
            id,
            name,
            warnings: Vec::new(),
        })
    }

    async fn inspect_container(&self, id: &str) -> Result<ContainerDetail, DockerError> {
        let c = self.find(id)?;
        let running = c.state.is_running();
        let nets = self.network_list().clone();
        let mut labels = BTreeMap::new();
        if let Some(r) = &c.compose {
            labels.insert(ComposeRef::PROJECT_LABEL.to_owned(), r.project.clone());
            if let Some(s) = &r.service {
                labels.insert(ComposeRef::SERVICE_LABEL.to_owned(), s.clone());
            }
            if let Some(d) = &r.working_dir {
                labels.insert(ComposeRef::WORKING_DIR_LABEL.to_owned(), d.clone());
            }
        }
        let raw = format!(
            "{{\n  \"Id\": \"{}\",\n  \"Name\": \"/{}\",\n  \"Config\": {{ \"Image\": \"{}\" }},\n  \"State\": {{ \"Status\": \"{}\" }},\n  \"Note\": \"sample data\"\n}}",
            c.id, c.name, c.image, c.status
        );
        let mut detail = ContainerDetail {
            id: c.id.clone(),
            name: c.name.clone(),
            image: c.image.clone(),
            image_id: format!("sha256:{}", fake_id(&c.image)),
            state: c.state,
            started_at: Some((c.created + 5).min(now())),
            finished_at: (!running).then(|| now() - HOUR),
            exit_code: c.exit_code,
            oom_killed: false,
            error: None,
            health: running.then(|| "healthy".to_owned()),
            restart_count: u32::from(c.state == ContainerState::Restarting) * 14,
            restart_policy: "unless-stopped".into(),
            created: c.created,
            command: "/docker-entrypoint.sh serve".into(),
            working_dir: Some("/app".into()),
            user: None,
            hostname: Some(c.id[..12].to_owned()),
            tty: false,
            env: vec![
                "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into(),
                "APP_ENV=production".into(),
                "DATABASE_URL=postgres://app:sample-password@db:5432/app".into(),
                "LOG_LEVEL=info".into(),
            ],
            labels,
            ports: c.ports.clone(),
            mounts: c
                .volumes
                .iter()
                .map(|m| nem_core::MountInfo {
                    kind: "volume".into(),
                    name: Some(m.name.clone()),
                    source: format!("/var/lib/docker/volumes/{}/_data", m.name),
                    destination: m.destination.clone(),
                    read_only: m.read_only,
                })
                .collect(),
            networks: c
                .networks
                .iter()
                .map(|l| {
                    let n = nets.iter().find(|n| n.network.id == l.network_id);
                    NetworkAttachment {
                        name: l.name.clone(),
                        ip: l.ip.clone().filter(|_| is_active(c.state)),
                        gateway: n.and_then(MockNetwork::gateway),
                        mac: None,
                        aliases: match n {
                            Some(n) if n.network.compose_project.is_some() => {
                                c.compose.iter().filter_map(|r| r.service.clone()).collect()
                            }
                            _ => Vec::new(),
                        },
                    }
                })
                .collect(),
            compose: c.compose.clone(),
            memory_limit: c.stats.map(|s| s.mem_limit_bytes),
            cpu_limit: Some(2.0),
            raw,
        };
        let runs = self.runs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(spec) = runs.get(&c.id) {
            detail.health = None;
            detail.restart_policy = spec.restart.api_name().into();
            detail.command = [spec.entrypoint.clone(), spec.command.clone()]
                .concat()
                .join(" ");
            detail.working_dir = spec.working_dir.clone();
            detail.user = spec.user.clone();
            detail.tty = spec.interactive;
            detail.env = spec.env.clone();
            detail.labels = spec.labels.clone();
            detail.memory_limit = spec.memory;
            detail.cpu_limit = spec.cpus;
            for m in spec.mounts.iter().filter(|m| m.kind == RunMountKind::Bind) {
                detail.mounts.push(nem_core::MountInfo {
                    kind: "bind".into(),
                    name: None,
                    source: m.source.clone(),
                    destination: m.target.clone(),
                    read_only: m.read_only,
                });
            }
        }
        Ok(detail)
    }

    async fn container_logs(
        &self,
        id: &str,
        query: &LogsQuery,
    ) -> Result<Vec<LogLine>, DockerError> {
        let c = self.find(id)?;
        // One line every 2 s, the last one "now" (or when it stopped).
        let end = if c.state.is_running() {
            now()
        } else {
            now() - HOUR
        };
        let end = end - end.rem_euclid(2);
        let tail = query.tail.unwrap_or(MAX_LOG_LINES).min(MAX_LOG_LINES) as i64;
        let start = match &query.after {
            Some(after) => crate::parse::unix_from_rfc3339(after).unwrap_or(end) + 1,
            None => end - (tail - 1) * 2,
        };
        let start = start.max(query.since.unwrap_or(i64::MIN));
        let mut out = Vec::new();
        let mut t = start + (start.rem_euclid(2));
        while t <= end {
            out.push(sample_log_line(t));
            t += 2;
        }
        Ok(out)
    }

    async fn container_stats(&self, id: &str) -> Result<ContainerStats, DockerError> {
        let c = self.find(id)?;
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or_default();
        let Some(s) = c.stats.filter(|_| c.state.is_running()) else {
            return Ok(ContainerStats {
                read_ms: now_ms,
                online_cpus: self.info.ncpu,
                ..ContainerStats::default()
            });
        };
        // A gentle wobble around the sample figures.
        let secs = now_ms as f64 / 1000.0;
        let wobble = 1.0 + 0.25 * (secs / 7.0).sin();
        let ms = now_ms as u64;
        Ok(ContainerStats {
            read_ms: now_ms,
            cpu_percent: Some(s.cpu_percent * wobble),
            cpu_total: 0,
            system_cpu: 0,
            online_cpus: self.info.ncpu,
            mem_used: (s.mem_used_bytes as f64 * (0.98 + 0.02 * wobble)) as u64,
            mem_limit: s.mem_limit_bytes,
            net_rx: ms * 1800,
            net_tx: ms * 640,
            blk_read: 0,
            blk_write: ms * 12,
            pids: Some(12),
        })
    }

    async fn list_files(&self, id: &str, path: &str) -> Result<DirListing, DockerError> {
        let c = self.find(id)?;
        self.files.list(&c.id, path, !c.state.is_running())
    }

    async fn read_file(&self, id: &str, path: &str) -> Result<FileContent, DockerError> {
        self.files.read(&self.find(id)?.id, path)
    }

    async fn download_file(
        &self,
        id: &str,
        path: &str,
        directory: bool,
        out: &mut (dyn AsyncWrite + Unpin + Send),
    ) -> Result<(), DockerError> {
        let id = self.find(id)?.id;
        self.files.download(&id, path, directory, out).await
    }

    async fn upload_file(&self, id: &str, dir: &str, file: Upload<'_>) -> Result<(), DockerError> {
        self.files.upload(&self.find(id)?.id, dir, file).await
    }

    async fn inspect_image(&self, reference: &str) -> Result<ImageDetail, DockerError> {
        let i = self.find_image(reference)?;
        Ok(sample_detail(&i))
    }

    async fn pull_image(
        &self,
        reference: &str,
        auth: Option<&RegistryAuth>,
    ) -> Result<PullResult, DockerError> {
        check_image_ref(reference)?;
        let reference = nem_core::with_default_tag(reference);
        // A registry is slow; long enough to see the "pulling" state.
        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
        if reference.ends_with(":nope") || reference.contains("does-not-exist") {
            return Err(DockerError::Api {
                status: 404,
                message: format!("manifest for {reference} not found: manifest unknown"),
            });
        }
        if reference.contains("private") && auth.is_none() {
            return Err(DockerError::RegistryAuth(format!(
                "pull access denied for {reference}, repository does not exist or may require 'docker login'"
            )));
        }
        if self.find_image(&reference).is_ok() {
            return Ok(PullResult {
                status: format!("Status: Image is up to date for {reference}"),
                reference,
                up_to_date: true,
            });
        }
        let size = (20 + fake_id(&reference).as_bytes()[0] as u64 % 200) * MB;
        let mut pulled = image(&reference, size);
        pulled.created = now() - 3 * DAY;
        // The tag moves to the new image; the old one is left dangling.
        let mut images = self.image_list();
        images.insert(0, pulled);
        Ok(PullResult {
            status: format!("Status: Downloaded newer image for {reference}"),
            reference,
            up_to_date: false,
        })
    }

    /// Any login works but the password `wrong`.
    async fn check_registry_login(&self, auth: &RegistryAuth) -> Result<(), DockerError> {
        if auth.password.as_str() == "wrong" {
            return Err(DockerError::Api {
                status: 401,
                message: "unauthorized: incorrect username or password".into(),
            });
        }
        Ok(())
    }

    async fn remove_image(
        &self,
        reference: &str,
        force: bool,
    ) -> Result<ImagesRemoved, DockerError> {
        let target = self.find_image(reference)?;
        let tag = nem_core::with_default_tag(reference);
        let by_tag = target.tags.contains(&tag);
        let mut images = self.image_list();

        // A tag of an image with other tags: only that tag goes.
        if by_tag && target.tags.len() > 1 && !force {
            if let Some(i) = images.iter_mut().find(|i| i.id == target.id) {
                i.tags.retain(|t| *t != tag);
            }
            return Ok(ImagesRemoved {
                untagged: vec![tag],
                ..Default::default()
            });
        }

        let users = self.users_of(&target.id);
        let short_id = target
            .id
            .trim_start_matches("sha256:")
            .get(..12)
            .unwrap_or("");
        // The daemon counts restarting and paused containers as running too.
        let busy = |c: &&ContainerSummary| {
            matches!(
                c.state,
                ContainerState::Running | ContainerState::Restarting | ContainerState::Paused
            )
        };
        if let Some(running) = users.iter().find(busy) {
            return Err(DockerError::Api {
                status: 409,
                message: format!(
                    "conflict: unable to delete {reference} (cannot be forced) - image is being used by running container {}",
                    running.short_id()
                ),
            });
        }
        if let Some(stopped) = users.first().filter(|_| !force) {
            return Err(DockerError::Api {
                status: 409,
                message: format!(
                    "conflict: unable to remove repository reference \"{reference}\" (must force) - container {} is using its referenced image {short_id}",
                    stopped.short_id()
                ),
            });
        }
        images.retain(|i| i.id != target.id);
        Ok(ImagesRemoved {
            untagged: target
                .tags
                .into_iter()
                .filter(|t| !t.starts_with("<none>"))
                .collect(),
            deleted: vec![target.id],
            space_reclaimed: 0,
        })
    }

    async fn prune_images(&self, all: bool) -> Result<ImagesRemoved, DockerError> {
        let used: std::collections::HashSet<String> =
            self.list().iter().map(|c| c.image_id.clone()).collect();
        let mut out = ImagesRemoved::default();
        self.image_list().retain(|i| {
            let unused = !used.contains(&i.id) && (all || i.is_dangling());
            if unused {
                out.untagged
                    .extend(i.tags.iter().filter(|t| !t.starts_with("<none>")).cloned());
                out.deleted.push(i.id.clone());
                out.space_reclaimed += i.size;
            }
            !unused
        });
        Ok(out)
    }

    async fn list_volumes(&self) -> Result<Vec<VolumeSummary>, DockerError> {
        Ok(self
            .volume_list()
            .iter()
            .map(|v| v.volume.clone())
            .collect())
    }

    async fn volume_usage(&self) -> Result<Vec<VolumeUsage>, DockerError> {
        // The daemon measures every volume: slow on a real host.
        tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        let vols = self.volume_list().clone();
        Ok(vols
            .into_iter()
            .map(|v| VolumeUsage {
                ref_count: Some(self.volume_users(&v.volume.name).len() as u32),
                size: Some(v.size),
                name: v.volume.name,
            })
            .collect())
    }

    async fn inspect_volume(&self, name: &str) -> Result<VolumeDetail, DockerError> {
        Ok(self.find_volume(name)?.detail())
    }

    async fn create_volume(&self, spec: &VolumeCreate) -> Result<VolumeDetail, DockerError> {
        let driver = spec.driver.as_deref().unwrap_or("local");
        if driver != "local" {
            return Err(DockerError::Api {
                status: 404,
                message: format!(
                    "create {}: error looking up volume plugin {driver}: plugin \"{driver}\" not found",
                    spec.name.as_deref().unwrap_or("")
                ),
            });
        }
        let name = match &spec.name {
            Some(n) => {
                check_volume_name(n)?;
                n.clone()
            }
            None => fake_id(&format!("new-{}-{}", now(), self.volume_list().len())),
        };
        // Like the daemon: creating a name that exists returns it.
        if let Ok(existing) = self.find_volume(&name) {
            return Ok(existing.detail());
        }
        let mut v = MockVolume::new(&name, spec.labels.clone(), 0, 0);
        v.options = spec.driver_opts.clone();
        let detail = v.detail();
        self.volume_list().insert(0, v);
        Ok(detail)
    }

    async fn remove_volume(&self, name: &str) -> Result<(), DockerError> {
        self.find_volume(name)?;
        let users = self.volume_users(name);
        if !users.is_empty() {
            let ids: Vec<&str> = users.iter().map(|c| c.id.as_str()).collect();
            return Err(DockerError::Api {
                status: 409,
                message: format!("remove {name}: volume is in use - [{}]", ids.join(", ")),
            });
        }
        self.volume_list().retain(|v| v.volume.name != name);
        Ok(())
    }

    async fn prune_volumes(&self, all: bool) -> Result<VolumesRemoved, DockerError> {
        let used: std::collections::HashSet<String> = self
            .list()
            .iter()
            .flat_map(|c| c.volumes.iter().map(|m| m.name.clone()))
            .collect();
        let mut out = VolumesRemoved::default();
        self.volume_list().retain(|v| {
            let gone = !used.contains(&v.volume.name) && (all || v.volume.anonymous);
            if gone {
                out.deleted.push(v.volume.name.clone());
                out.space_reclaimed += v.size;
            }
            !gone
        });
        Ok(out)
    }

    async fn list_networks(&self) -> Result<Vec<NetworkSummary>, DockerError> {
        Ok(self
            .network_list()
            .iter()
            .map(|n| n.network.clone())
            .collect())
    }

    async fn inspect_network(&self, network: &str) -> Result<NetworkDetail, DockerError> {
        let n = self.find_network(network)?;
        Ok(n.detail(&self.network_users(&n.network.id)))
    }

    async fn create_network(&self, spec: &NetworkCreate) -> Result<NetworkDetail, DockerError> {
        check_network_ref(&spec.name)?;
        let api = |status, message: String| Err(DockerError::Api { status, message });
        if self
            .network_list()
            .iter()
            .any(|n| n.network.name == spec.name)
        {
            return api(
                409,
                format!("network with name {} already exists", spec.name),
            );
        }
        let driver = spec.driver.as_deref().unwrap_or("bridge");
        match driver {
            "bridge" | "macvlan" | "ipvlan" => {}
            "overlay" => {
                return api(
                    503,
                    "This node is not a swarm manager. Use \"docker swarm init\" or \"docker swarm join\" to connect this node to swarm and try again.".into(),
                );
            }
            other => {
                return api(404, format!("plugin \"{other}\" not found"));
            }
        }
        let taken: Vec<(std::net::Ipv4Addr, u8)> = self
            .network_list()
            .iter()
            .filter_map(MockNetwork::subnet)
            .collect();
        let overlaps = |a: std::net::Ipv4Addr, p: u8| {
            taken.iter().any(|&(b, q)| {
                let m = p.min(q);
                nem_core::network::cidr_contains(a.into(), m, b.into())
            })
        };
        let mut pool = match &spec.subnet {
            Some(s) => {
                let Some((std::net::IpAddr::V4(a), p)) = nem_core::parse_cidr(s) else {
                    return api(400, format!("invalid subnet {s}"));
                };
                if overlaps(a, p) {
                    return api(
                        403,
                        "Pool overlaps with other one on this address space".into(),
                    );
                }
                let mut pool = pool(s);
                if let Some(g) = &spec.gateway {
                    pool.gateway = Some(g.clone());
                }
                pool.ip_range = spec.ip_range.clone();
                pool
            }
            // Like the daemon: the next free 172.x.0.0/16.
            None => match (24..32u8)
                .map(|x| std::net::Ipv4Addr::new(172, x, 0, 0))
                .find(|a| !overlaps(*a, 16))
            {
                Some(a) => pool(&format!("{a}/16")),
                None => {
                    return api(
                        403,
                        "could not find an available, non-overlapping IPv4 address pool".into(),
                    );
                }
            },
        };
        if spec.subnet.is_none() {
            pool.ip_range = None;
        }
        let mut n = MockNetwork::from_fields(NetworkFields {
            id: fake_id(&format!("net-{}-{}", spec.name, now())),
            name: spec.name.clone(),
            driver: driver.to_owned(),
            scope: "local".into(),
            created: now(),
            internal: spec.internal,
            attachable: spec.attachable,
            ipv6: spec.ipv6,
            pools: vec![pool],
            labels: spec.labels.clone(),
            ..Default::default()
        });
        n.options.extend(spec.options.clone());
        let detail = n.detail(&[]);
        self.network_list().push(n);
        Ok(detail)
    }

    async fn remove_network(&self, network: &str) -> Result<(), DockerError> {
        let n = self.find_network(network)?;
        let forbidden = |message: String| {
            Err(DockerError::Api {
                status: 403,
                message,
            })
        };
        if nem_core::is_predefined_network(&n.network.name) {
            return forbidden(format!(
                "{} is a pre-defined network and cannot be removed",
                n.network.name
            ));
        }
        // Only running containers hold it; stopped ones lose it.
        if self
            .network_users(&n.network.id)
            .iter()
            .any(|c| is_active(c.state))
        {
            return forbidden(format!(
                "error while removing network: network {} id {} has active endpoints",
                n.network.name, n.network.id
            ));
        }
        self.network_list().retain(|x| x.network.id != n.network.id);
        Ok(())
    }

    async fn connect_network(
        &self,
        network: &str,
        spec: &NetworkConnect,
    ) -> Result<(), DockerError> {
        let n = self.find_network(network)?;
        let c = self.find(&spec.container)?;
        let api = |status, message: String| Err(DockerError::Api { status, message });
        if matches!(n.network.driver.as_str(), "host" | "null") {
            return api(
                400,
                format!(
                    "container cannot be disconnected from host network or connected to {} network",
                    n.network.name
                ),
            );
        }
        if c.networks.iter().any(|l| l.network_id == n.network.id) {
            return api(
                403,
                format!(
                    "endpoint with name {} already exists in network {}",
                    c.name, n.network.name
                ),
            );
        }
        let taken: Vec<String> = self
            .network_users(&n.network.id)
            .iter()
            .flat_map(|u| u.networks.iter())
            .filter(|l| l.network_id == n.network.id)
            .filter_map(|l| l.ip.clone())
            .collect();
        if let Some(ip) = &spec.ipv4 {
            let user_subnet = n.network.pools.iter().any(|p| p.subnet.is_some())
                && !nem_core::is_predefined_network(&n.network.name);
            if !user_subnet {
                return api(
                    400,
                    "user specified IP address is supported only when connecting to networks with user configured subnets".into(),
                );
            }
            let inside = n.subnet().is_some_and(|(a, p)| {
                ip.parse::<std::net::IpAddr>()
                    .is_ok_and(|i| nem_core::network::cidr_contains(a.into(), p, i))
            });
            if !inside {
                return api(
                    400,
                    format!("no configured subnet contains IP address {ip}"),
                );
            }
            if taken.contains(ip) || n.gateway().as_ref() == Some(ip) {
                return api(403, format!("Address already in use: {ip}"));
            }
        }
        let mut list = self.list();
        if let Some(target) = list.iter_mut().find(|x| x.id == c.id) {
            match &spec.ipv4 {
                Some(ip) => target.networks.push(ContainerNetwork {
                    name: n.network.name.clone(),
                    network_id: n.network.id.clone(),
                    ip: Some(ip.clone()),
                }),
                None => attach_to(target, &n, &taken),
            }
        }
        Ok(())
    }

    async fn disconnect_network(
        &self,
        network: &str,
        container: &str,
        _force: bool,
    ) -> Result<(), DockerError> {
        let n = self.find_network(network)?;
        let c = self.find(container)?;
        if !c.networks.iter().any(|l| l.network_id == n.network.id) {
            return Err(DockerError::Api {
                status: 403,
                message: format!(
                    "container {} is not connected to network {}",
                    c.id, n.network.name
                ),
            });
        }
        if let Some(target) = self.list().iter_mut().find(|x| x.id == c.id) {
            target.networks.retain(|l| l.network_id != n.network.id);
        }
        Ok(())
    }

    async fn prune_networks(&self) -> Result<NetworksRemoved, DockerError> {
        let active: std::collections::HashSet<String> = self
            .list()
            .iter()
            .filter(|c| is_active(c.state))
            .flat_map(|c| c.networks.iter().map(|l| l.network_id.clone()))
            .collect();
        let mut out = NetworksRemoved::default();
        self.network_list().retain(|n| {
            let gone = !n.network.builtin && !active.contains(&n.network.id);
            if gone {
                out.deleted.push(n.network.name.clone());
            }
            !gone
        });
        Ok(out)
    }
}

/// A plausible web-app log line for second `t`.
fn sample_log_line(t: i64) -> LogLine {
    const PATHS: &[&str] = &[
        "GET /api/v1/products 200 12ms",
        "GET /healthz 200 1ms",
        "POST /api/v1/cart 201 31ms",
        "GET /api/v1/products/8812 200 8ms",
        "GET /api/v1/me 401 2ms",
        "DELETE /api/v1/cart/77 204 11ms",
    ];
    let n = (t / 2) as usize;
    let (stream, text) = match n % 23 {
        7 => (
            LogStream::Stdout,
            "WARN  db pool 18/20 connections in use".to_owned(),
        ),
        15 => (
            LogStream::Stderr,
            format!(
                "ERROR payment upstream timeout after 5000ms order_id={}",
                88000 + n % 1000
            ),
        ),
        _ => (
            LogStream::Stdout,
            format!("INFO  http {}", PATHS[n % PATHS.len()]),
        ),
    };
    LogLine {
        stream,
        ts: Some(rfc3339_utc(t)),
        text,
    }
}

/// Unix seconds → `YYYY-MM-DDTHH:MM:SS.000000000Z` (civil_from_days).
fn rfc3339_utc(t: i64) -> String {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000000000Z",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

/// A sample image. Names like `<none>:<none>#2` stand for dangling images.
fn image(tag: &str, size: u64) -> ImageSummary {
    let dangling = tag.starts_with("<none>");
    // Spread build dates over a few weeks so the list sorts visibly.
    let age = DAY * (2 + i64::from(fake_id(tag).as_bytes()[1] % 40));
    ImageSummary {
        id: image_id(tag),
        tags: if dangling {
            vec!["<none>:<none>".into()]
        } else {
            vec![tag.into()]
        },
        size,
        created: now() - age,
        containers: None,
    }
}

/// Id of the sample image tagged `tag`.
fn image_id(tag: &str) -> String {
    format!("sha256:{}", fake_id(tag))
}

/// Inspect data for a sample image: its config is guessed from the name.
fn sample_detail(i: &ImageSummary) -> ImageDetail {
    let tag = i.tags.first().filter(|t| !t.starts_with("<none>"));
    let repo = tag
        .map(|t| t.rsplit_once(':').map_or(t.as_str(), |(r, _)| r))
        .unwrap_or("");
    let name = repo.rsplit('/').next().unwrap_or(repo);
    let (entrypoint, cmd, ports): (&[&str], &[&str], &[&str]) = match name {
        "nginx" => (
            &["/docker-entrypoint.sh"],
            &["nginx", "-g", "daemon off;"],
            &["80/tcp"],
        ),
        "redis" => (&["docker-entrypoint.sh"], &["redis-server"], &["6379/tcp"]),
        "postgres" => (&["docker-entrypoint.sh"], &["postgres"], &["5432/tcp"]),
        "prometheus" => (
            &["/bin/prometheus"],
            &["--config.file=/etc/prometheus/prometheus.yml"],
            &["9090/tcp"],
        ),
        "grafana" => (&["/run.sh"], &[], &["3000/tcp"]),
        "shop-api" => (&[], &["node", "dist/server.js"], &["80/tcp"]),
        _ => (&[], &["/bin/sh"], &[]),
    };
    let strs = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let base = (i.size as f64 * 0.55) as u64;
    let deps = (i.size as f64 * 0.35) as u64;
    let app = i.size - base - deps;
    let step = |ago: i64, by: &str, size: u64| ImageLayer {
        created: i.created - ago,
        created_by: by.to_owned(),
        size,
        comment: (size > 0).then(|| "buildkit.dockerfile.v0".to_owned()),
    };
    let history = vec![
        step(0, &format!("CMD {:?}", cmd), 0),
        step(0, &format!("ENTRYPOINT {:?}", entrypoint), 0),
        step(0, "EXPOSE map[80/tcp:{}]", 0),
        step(10, "COPY . /app # buildkit", app),
        step(
            60,
            "RUN /bin/sh -c apt-get update && apt-get install -y --no-install-recommends ca-certificates curl # buildkit",
            deps,
        ),
        step(
            120,
            "ENV PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
            0,
        ),
        step(9 * DAY, "ADD file:5d7b2a in /", base),
    ];
    let mut labels = BTreeMap::new();
    if name == "shop-api" {
        labels.insert(
            "org.opencontainers.image.source".to_owned(),
            "https://github.com/nem/shop-api".to_owned(),
        );
    }
    labels.insert(
        "org.opencontainers.image.created".to_owned(),
        rfc3339_utc(i.created),
    );
    ImageDetail {
        id: i.id.clone(),
        tags: i
            .tags
            .iter()
            .filter(|t| !t.starts_with("<none>"))
            .cloned()
            .collect(),
        digests: tag
            .map(|_| vec![format!("{repo}@sha256:{}", fake_id(repo))])
            .unwrap_or_default(),
        created: i.created,
        size: i.size,
        platform: "linux/amd64".into(),
        author: None,
        entrypoint: strs(entrypoint),
        cmd: strs(cmd),
        working_dir: (name == "shop-api").then(|| "/app".to_owned()),
        user: (name == "shop-api").then(|| "node".to_owned()),
        env: vec![
            "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into(),
            format!(
                "{}_VERSION=1.0",
                name.to_ascii_uppercase().replace('-', "_")
            ),
        ],
        exposed_ports: strs(ports),
        volumes: if name == "postgres" {
            vec!["/var/lib/postgresql/data".into()]
        } else {
            vec![]
        },
        labels,
        layer_count: 3,
        history,
        raw: format!(
            "{{\n  \"Id\": \"{}\",\n  \"RepoTags\": {:?},\n  \"Size\": {},\n  \"Note\": \"sample data\"\n}}",
            i.id, i.tags, i.size
        ),
    }
}

/// Compose files of the sample projects and the containers a `down` took
/// away (an `up` brings them back).
#[derive(Debug, Default)]
struct MockCompose {
    files: BTreeMap<String, String>,
    down: BTreeMap<String, Vec<ContainerSummary>>,
}

const SHOP_API_COMPOSE: &str = "services:
  api:
    image: ghcr.io/nem/shop-api:1.8.2
    env_file: .env
    ports: [\"8080:80\"]
    volumes:
      - uploads:/app/uploads
    depends_on: [redis]
  worker:
    image: ghcr.io/nem/shop-api:1.8.2
    command: [\"worker\"]
    env_file: .env
    volumes:
      - uploads:/app/uploads:ro
  redis:
    image: redis:7.4-alpine
    volumes:
      - redis-data:/data
  nginx:
    image: nginx:1.27
    ports: [\"80:80\", \"443:443\"]
    networks: [default, proxy]

volumes:
  uploads: {}
  redis-data: {}

networks:
  proxy:
    external: true
";

const SHOP_API_ENV: &str = "# Read by api and worker\nAPP_ENV=production\nREDIS_URL=redis://redis:6379/0\nLOG_LEVEL=info\n";

const MONITORING_COMPOSE: &str = "services:
  prometheus:
    image: prom/prometheus:v2.54
    ports: [\"9090:9090\"]
    volumes:
      - prometheus-data:/prometheus
  grafana:
    image: grafana/grafana:11.2
    ports: [\"3000:3000\"]
    volumes:
      - grafana-data:/var/lib/grafana
    networks: [default, proxy]

volumes:
  prometheus-data: {}
  grafana-data: {}

networks:
  proxy:
    external: true
";

/// What the sample host's "Compose" says about a file: a rough stand-in
/// for `docker compose config` (indentation, `key: value` lines).
fn mock_compose_problem(content: &str, kind: ComposeFileKind) -> Option<String> {
    for (i, line) in content.lines().enumerate() {
        let n = i + 1;
        let body = line.trim();
        if body.is_empty() || body.starts_with('#') {
            continue;
        }
        match kind {
            ComposeFileKind::Env => {
                let key = body.split('=').next().unwrap_or_default();
                let valid = body.contains('=')
                    && key
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                if !valid {
                    return Some(format!(
                        "failed to read .env: line {n}: unexpected character in variable name {body:?}"
                    ));
                }
            }
            ComposeFileKind::Config => {
                if line.starts_with('\t') || line.trim_start_matches(' ').starts_with('\t') {
                    return Some(format!(
                        "yaml: line {n}: found character that cannot start any token"
                    ));
                }
                if !body.starts_with('-') && !body.contains(':') {
                    return Some(format!("yaml: line {n}: could not find expected ':'"));
                }
            }
        }
    }
    if kind == ComposeFileKind::Config && !content.lines().any(|l| l.starts_with("services:")) {
        return Some("no service is defined: the file has no top-level `services:`".into());
    }
    None
}

/// `YYYYmmdd-HHMMSS` (UTC) for a Unix time, like `date +%Y%m%d-%H%M%S`.
fn backup_stamp(t: i64) -> String {
    let (days, secs) = (t.div_euclid(DAY), t.rem_euclid(DAY));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

impl MockDocker {
    fn compose_kind(project: &ComposeProject, path: &str) -> ComposeFileKind {
        if path == project.env_file() {
            ComposeFileKind::Env
        } else {
            ComposeFileKind::Config
        }
    }

    fn compose_file(&self, project: &ComposeProject, path: &str) -> ComposeFile {
        let content = self.compose_store().files.get(path).cloned();
        ComposeFile {
            path: path.to_owned(),
            kind: Self::compose_kind(project, path),
            exists: content.is_some(),
            version: nem_core::content_version(content.as_deref().unwrap_or("").as_bytes()),
            content: content.unwrap_or_default(),
        }
    }
}

impl ComposeApi for MockDocker {
    async fn compose_files(
        &self,
        project: &ComposeProject,
    ) -> Result<Vec<ComposeFile>, ComposeError> {
        check_compose_target(project, None)?;
        let mut files = Vec::new();
        for path in &project.config_files {
            let f = self.compose_file(project, path);
            if !f.exists {
                return Err(ComposeError::Failed(format!("{path}: no such file")));
            }
            files.push(f);
        }
        if files.is_empty() {
            return Err(ComposeError::Failed(format!(
                "no Compose file in {}",
                project.working_dir
            )));
        }
        files.push(self.compose_file(project, &project.env_file()));
        Ok(files)
    }

    async fn compose_check(
        &self,
        project: &ComposeProject,
        path: &str,
        content: &str,
    ) -> Result<ComposeCheck, ComposeError> {
        check_compose_target(project, Some(path))?;
        let problem = mock_compose_problem(content, Self::compose_kind(project, path));
        Ok(ComposeCheck {
            ok: problem.is_none(),
            output: problem.unwrap_or_default(),
        })
    }

    async fn compose_save(
        &self,
        project: &ComposeProject,
        save: &ComposeSave,
    ) -> Result<ComposeSaved, ComposeError> {
        check_compose_target(project, Some(&save.path))?;
        let kind = Self::compose_kind(project, &save.path);
        if self.compose_file(project, &save.path).version != save.base_version {
            return Err(ComposeError::Changed(save.path.clone()));
        }
        if let Some(problem) = mock_compose_problem(&save.content, kind) {
            return Err(ComposeError::Invalid(problem));
        }
        let mut store = self.compose_store();
        let backup = store.files.get(&save.path).cloned().map(|old| {
            let (dir, name) = save.path.rsplit_once('/').unwrap_or(("", &save.path));
            let path = format!("{dir}/{BACKUP_DIR}/{name}.{}", backup_stamp(now()));
            store.files.insert(path.clone(), old);
            path
        });
        store.files.insert(save.path.clone(), save.content.clone());
        drop(store);
        Ok(ComposeSaved {
            file: self.compose_file(project, &save.path),
            backup,
        })
    }

    async fn compose_run(
        &self,
        project: &ComposeProject,
        action: ComposeAction,
    ) -> Result<ComposeRun, ComposeError> {
        check_compose_target(project, None)?;
        let started = std::time::Instant::now();
        let ours = |c: &ContainerSummary| {
            c.compose
                .as_ref()
                .is_some_and(|r| r.project == project.name)
        };
        let mut lines = Vec::new();
        {
            let mut list = self.list();
            if action == ComposeAction::Up
                && let Some(mut back) = self.compose_store().down.remove(&project.name)
            {
                for c in &mut back {
                    c.state = ContainerState::Created;
                    lines.push(format!(" Container {}  Created", c.name));
                }
                list.extend(back);
            }
            if action == ComposeAction::Down {
                let (gone, kept): (Vec<_>, Vec<_>) = list.drain(..).partition(|c| ours(c));
                *list = kept;
                for c in &gone {
                    lines.push(format!(" Container {}  Stopped", c.name));
                    lines.push(format!(" Container {}  Removed", c.name));
                }
                if !gone.is_empty() {
                    self.compose_store().down.insert(project.name.clone(), gone);
                }
            }
            let mut names: Vec<&mut ContainerSummary> =
                list.iter_mut().filter(|c| ours(c)).collect();
            names.sort_by(|a, b| a.name.cmp(&b.name));
            for c in names {
                let (state, word) = match action {
                    ComposeAction::Up if c.state == ContainerState::Running => {
                        lines.push(format!(" Container {}  Running", c.name));
                        continue;
                    }
                    ComposeAction::Up => (ContainerState::Running, "Started"),
                    ComposeAction::Restart => (ContainerState::Running, "Started"),
                    ComposeAction::Stop => (ContainerState::Exited, "Stopped"),
                    ComposeAction::Pull | ComposeAction::Down => {
                        if action == ComposeAction::Pull {
                            let svc = c.compose.as_ref().and_then(|r| r.service.clone());
                            lines.push(format!(" {} Pulled", svc.unwrap_or_default()));
                        }
                        continue;
                    }
                };
                c.state = state;
                c.exit_code = (state == ContainerState::Exited).then_some(0);
                c.status = if state == ContainerState::Running {
                    "Up 1 second".into()
                } else {
                    "Exited (0) 1 second ago".into()
                };
                if state != ContainerState::Running {
                    c.stats = None;
                }
                lines.push(format!(" Container {}  {word}", c.name));
            }
        }
        if lines.is_empty() {
            lines.push(format!("no container found for project {:?}", project.name));
        }
        let output = lines.join("\n") + "\n";
        Ok(ComposeRun {
            action,
            command: format!("docker compose {}", action.args().join(" ")),
            ok: true,
            exit_code: Some(0),
            output,
            truncated: false,
            duration_ms: started.elapsed().as_millis() as u64,
            finished_at: now(),
        })
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// Deterministic 64-hex-char id derived from the name (FNV-1a, repeated).
fn fake_id(name: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut out = String::with_capacity(64);
    while out.len() < 64 {
        for b in name.bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        out.push_str(&format!("{h:016x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shop_project() -> ComposeProject {
        ComposeProject {
            name: "shop-api".into(),
            working_dir: "/srv/shop-api".into(),
            config_files: vec!["/srv/shop-api/docker-compose.yml".into()],
        }
    }

    #[tokio::test]
    async fn compose_calls_change_the_sample_state() {
        let d = MockDocker::sample_api_host();
        let p = shop_project();
        let files = d.compose_files(&p).await.unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[1].path, "/srv/shop-api/.env");
        assert!(files[1].exists);

        // Not a file of the project.
        assert!(matches!(
            d.compose_check(&p, "/etc/passwd", "x").await,
            Err(ComposeError::NotEditable(_))
        ));
        let bad = d
            .compose_check(&p, &files[0].path, "services:\n\tapi: {}\n")
            .await
            .unwrap();
        assert!(!bad.ok && bad.output.contains("line 2"));

        let edited = files[0].content.replace("1.8.2", "1.8.3");
        let save = ComposeSave {
            path: files[0].path.clone(),
            content: edited.clone(),
            base_version: files[0].version.clone(),
        };
        let saved = d.compose_save(&p, &save).await.unwrap();
        assert_eq!(saved.file.content, edited);
        let backup = saved.backup.unwrap();
        assert!(backup.starts_with("/srv/shop-api/.nem-backup/docker-compose.yml.20"));
        // Saving again from the old version is refused.
        assert!(matches!(
            d.compose_save(&p, &save).await,
            Err(ComposeError::Changed(_))
        ));

        let down = d.compose_run(&p, ComposeAction::Down).await.unwrap();
        assert!(down.output.contains("shop-api-api-1  Removed"));
        assert_eq!(d.list_containers(true).await.unwrap().len(), 3);
        let up = d.compose_run(&p, ComposeAction::Up).await.unwrap();
        assert!(up.output.contains("shop-api-api-1  Started"));
        let all = d.list_containers(true).await.unwrap();
        assert_eq!(all.len(), 7);
        assert!(
            all.iter()
                .filter(|c| c.name.starts_with("shop-api"))
                .all(|c| c.state == ContainerState::Running)
        );
    }

    #[test]
    fn backup_stamps() {
        assert_eq!(backup_stamp(0), "19700101-000000");
        assert_eq!(backup_stamp(1_766_150_130), "20251219-131530");
        assert_eq!(backup_stamp(951_782_400), "20000229-000000");
    }

    #[tokio::test]
    async fn sample_host_lists_running_or_all() {
        let d = MockDocker::sample_api_host();
        let all = d.list_containers(true).await.unwrap();
        let running = d.list_containers(false).await.unwrap();
        assert_eq!(all.len(), 7);
        assert_eq!(running.len(), 5);
        assert_eq!(d.server_info().await.unwrap().containers_running, 5);
        assert!(all.iter().all(|c| c.id.len() == 64));
    }

    #[tokio::test]
    async fn actions_change_the_sample_state() {
        let d = MockDocker::sample_small_host("t");
        let copy = d.clone();
        d.container_action("t-app-1", ContainerAction::Stop)
            .await
            .unwrap();
        let c = &copy.list_containers(true).await.unwrap()[0];
        assert_eq!(c.state, ContainerState::Exited);
        assert_eq!(copy.server_info().await.unwrap().containers_running, 0);
        assert!(
            d.container_action("t-app-1", ContainerAction::Kill)
                .await
                .is_err()
        );
        d.remove_container("t-app-1", false, false).await.unwrap();
        assert_eq!(d.container_count(), 0);
    }

    #[tokio::test]
    async fn run_makes_a_container() {
        use nem_core::{PortPublish, RunMount};
        let d = MockDocker::sample_api_host();
        let mut spec = ContainerRun {
            image: "nginx:1.27".into(),
            name: Some("web".into()),
            env: vec!["A=1".into()],
            ports: vec![PortPublish {
                host_ip: None,
                host_port: Some(8088),
                container_port: 80,
                protocol: "tcp".into(),
            }],
            mounts: vec![RunMount {
                kind: RunMountKind::Volume,
                source: "web-data".into(),
                target: "/data".into(),
                read_only: false,
            }],
            network: Some("proxy".into()),
            ..Default::default()
        };
        let made = d.run_container(&spec, None).await.unwrap();
        assert_eq!(made.name, "web");
        let c = d.inspect_container(&made.id).await.unwrap();
        assert_eq!(c.env, ["A=1"]);
        assert_eq!(c.networks[0].name, "proxy");
        assert_eq!(c.ports[0].public_port, Some(8088));
        assert!(d.inspect_volume("web-data").await.is_ok());

        let status = |e| match e {
            DockerError::Api { status, .. } => status,
            other => panic!("{other}"),
        };
        assert_eq!(status(d.run_container(&spec, None).await.unwrap_err()), 409);
        spec.name = Some("web-2".into());
        let before = d.container_count();
        assert_eq!(status(d.run_container(&spec, None).await.unwrap_err()), 500);
        assert_eq!(d.container_count(), before, "a taken port leaves nothing");
    }

    #[tokio::test]
    async fn image_calls_change_the_sample_state() {
        let d = MockDocker::sample_api_host();
        let count = |d: &MockDocker| d.image_list().len();
        let before = count(&d);
        let images = d.list_images().await.unwrap();
        let api = images
            .iter()
            .find(|i| i.tags[0] == "ghcr.io/nem/shop-api:1.8.2")
            .unwrap();
        assert_eq!(api.containers, Some(2));

        let detail = d.inspect_image("nginx:1.27").await.unwrap();
        assert_eq!(detail.exposed_ports, ["80/tcp"]);
        assert_eq!(
            d.inspect_image(&detail.id[7..19]).await.unwrap().id,
            detail.id
        );

        // In use by a running container: refused even with force.
        let err = d.remove_image("nginx:1.27", true).await.unwrap_err();
        assert!(matches!(err, DockerError::Api { status: 409, .. }));
        // Used by a stopped container: needs force.
        assert!(d.remove_image("restic/restic:0.17", false).await.is_err());
        d.remove_image("restic/restic:0.17", true).await.unwrap();
        // One of two tags: untag only.
        let r = d.remove_image("alpine:latest", false).await.unwrap();
        assert_eq!((r.untagged.len(), r.deleted.len()), (1, 0));
        assert_eq!(count(&d), before - 1);

        let pulled = d.pull_image("nginx", None).await.unwrap();
        assert_eq!(pulled.reference, "nginx:latest");
        assert!(!pulled.up_to_date);
        assert!(d.pull_image("nginx:latest", None).await.unwrap().up_to_date);
        assert!(d.pull_image("nginx:nope", None).await.is_err());

        let pruned = d.prune_images(false).await.unwrap();
        assert_eq!(pruned.deleted.len(), 5, "the dangling ones");
        let all = d.prune_images(true).await.unwrap();
        assert!(all.untagged.contains(&"postgres:16".to_owned()));
        let left = d.list_images().await.unwrap();
        assert!(left.iter().all(|i| i.containers.unwrap() > 0));
    }

    #[tokio::test]
    async fn volume_calls_change_the_sample_state() {
        let d = MockDocker::sample_api_host();
        let vols = d.list_volumes().await.unwrap();
        assert_eq!(vols.len(), 9);
        assert_eq!(vols.iter().filter(|v| v.anonymous).count(), 3);
        let usage = d.volume_usage().await.unwrap();
        let uploads = usage.iter().find(|u| u.name == "shop-api_uploads").unwrap();
        assert_eq!(uploads.ref_count, Some(2));
        let df = d.disk_usage().await.unwrap();
        assert_eq!(df.volumes.count, 9);
        assert_eq!(df.volumes.reclaimable, (2_150 + 640 + 4) * MB);

        // In use, even by a stopped container: refused.
        let err = d.remove_volume("restic-cache").await.unwrap_err();
        assert!(matches!(err, DockerError::Api { status: 409, .. }));
        assert!(d.remove_volume("../x").await.is_err());
        assert!(matches!(
            d.inspect_volume("nope").await.unwrap_err(),
            DockerError::Api { status: 404, .. }
        ));

        let spec = VolumeCreate {
            name: Some("media".into()),
            ..Default::default()
        };
        let made = d.create_volume(&spec).await.unwrap();
        assert_eq!(made.volume.name, "media");
        assert_eq!(d.create_volume(&spec).await.unwrap().volume.name, "media");
        let anon = d.create_volume(&VolumeCreate::default()).await.unwrap();
        assert!(anon.volume.anonymous);
        let bad = VolumeCreate {
            driver: Some("nfs-plugin".into()),
            ..Default::default()
        };
        assert!(d.create_volume(&bad).await.is_err());
        d.remove_volume("media").await.unwrap();

        // Anonymous first (the one nginx mounts stays), then the rest.
        let pruned = d.prune_volumes(false).await.unwrap();
        assert_eq!(pruned.deleted.len(), 3, "two samples + the one made above");
        let all = d.prune_volumes(true).await.unwrap();
        assert_eq!(all.deleted, ["pgdata-old"]);
        assert_eq!(all.space_reclaimed, 2_150 * MB);

        // Removing a container with `volumes` takes its anonymous volume.
        d.remove_container("shop-api-nginx-1", true, true)
            .await
            .unwrap();
        assert!(d.list_volumes().await.unwrap().iter().all(|v| !v.anonymous));
        let mounts = d.inspect_container("shop-api-api-1").await.unwrap().mounts;
        assert_eq!(mounts[0].name.as_deref(), Some("shop-api_uploads"));
    }

    #[tokio::test]
    async fn network_calls_change_the_sample_state() {
        let d = MockDocker::sample_api_host();
        let nets = d.list_networks().await.unwrap();
        assert_eq!(nets.len(), 9);
        assert_eq!(nets.iter().filter(|n| n.builtin).count(), 3);
        let containers = d.list_containers(true).await.unwrap();
        let nginx = containers
            .iter()
            .find(|c| c.name == "shop-api-nginx-1")
            .unwrap();
        assert_eq!(nginx.networks.len(), 2);
        let backup = containers
            .iter()
            .find(|c| c.name == "backup-nightly")
            .unwrap();
        assert_eq!(backup.networks[0].ip, None, "stopped: no address");

        let shop = d.inspect_network("shop-api_default").await.unwrap();
        assert_eq!(shop.network.compose_project.as_deref(), Some("shop-api"));
        assert_eq!(shop.endpoints.len(), 4);
        assert_eq!(shop.endpoints[0].ipv4.as_deref(), Some("172.20.0.2/16"));
        let by_id = d.inspect_network(&shop.network.id[..12]).await.unwrap();
        assert_eq!(by_id.network.name, "shop-api_default");
        let detail = d.inspect_container("shop-api-nginx-1").await.unwrap();
        assert_eq!(detail.networks.len(), 2);
        assert_eq!(detail.networks[0].gateway.as_deref(), Some("172.20.0.1"));

        let forbidden = |e: DockerError| matches!(e, DockerError::Api { status: 403, .. });
        assert!(forbidden(d.remove_network("bridge").await.unwrap_err()));
        assert!(forbidden(d.remove_network("proxy").await.unwrap_err()));
        assert!(d.remove_network("../x").await.is_err());

        let spec = NetworkCreate {
            name: "backend".into(),
            subnet: Some("10.89.0.0/24".into()),
            internal: true,
            ..Default::default()
        };
        let made = d.create_network(&spec).await.unwrap();
        assert_eq!(made.network.pools[0].gateway.as_deref(), Some("10.89.0.1"));
        assert!(made.network.internal);
        let dup = d.create_network(&spec).await.unwrap_err();
        assert!(matches!(dup, DockerError::Api { status: 409, .. }));
        let overlap = NetworkCreate {
            name: "other".into(),
            subnet: Some("10.89.0.128/25".into()),
            ..Default::default()
        };
        assert!(forbidden(d.create_network(&overlap).await.unwrap_err()));
        let auto = NetworkCreate {
            name: "auto".into(),
            ..Default::default()
        };
        let auto = d.create_network(&auto).await.unwrap();
        assert_eq!(
            auto.network.pools[0].subnet.as_deref(),
            Some("172.24.0.0/16")
        );

        // Connect with a fixed address, then disconnect.
        let join = NetworkConnect {
            container: "shop-api-api-1".into(),
            aliases: vec![],
            ipv4: Some("10.89.0.50".into()),
        };
        d.connect_network("backend", &join).await.unwrap();
        assert!(forbidden(
            d.connect_network("backend", &join).await.unwrap_err()
        ));
        let detail = d.inspect_network("backend").await.unwrap();
        assert_eq!(detail.endpoints[0].ipv4.as_deref(), Some("10.89.0.50/24"));
        let other = NetworkConnect {
            container: "shop-api-worker-1".into(),
            ipv4: Some("10.89.0.50".into()),
            ..Default::default()
        };
        assert!(d.connect_network("backend", &other).await.is_err(), "taken");
        let on_bridge = NetworkConnect {
            ipv4: Some("172.17.0.9".into()),
            ..other.clone()
        };
        assert!(d.connect_network("bridge", &on_bridge).await.is_err());
        assert!(d.connect_network("host", &other).await.is_err());
        d.disconnect_network("backend", "shop-api-api-1", false)
            .await
            .unwrap();
        assert!(
            d.disconnect_network("backend", "shop-api-api-1", false)
                .await
                .is_err()
        );

        // Prune: unused ones and the one only a stopped container uses; the
        // stopped container then cannot start.
        let pruned = d.prune_networks().await.unwrap();
        let mut deleted = pruned.deleted.clone();
        deleted.sort();
        assert_eq!(
            deleted,
            [
                "auto",
                "backend",
                "backup-net",
                "ci-runner_default",
                "legacy-net"
            ]
        );
        let err = d
            .container_action("backup-nightly", ContainerAction::Start)
            .await
            .unwrap_err();
        assert!(matches!(err, DockerError::Api { status: 404, .. }));
        assert_eq!(d.list_networks().await.unwrap().len(), 6);
    }

    #[tokio::test]
    async fn sample_logs_follow_without_repeats() {
        let d = MockDocker::sample_small_host("t");
        let id = "t-app-1";
        let first = d
            .container_logs(
                id,
                &LogsQuery {
                    tail: Some(50),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(first.len(), 50);
        let last = first.last().unwrap().ts.clone();
        let more = d
            .container_logs(
                id,
                &LogsQuery {
                    after: last.clone(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(more.iter().all(|l| l.ts > last));
        assert_eq!(rfc3339_utc(1_734_603_663), "2024-12-19T10:21:03.000000000Z");
    }
}

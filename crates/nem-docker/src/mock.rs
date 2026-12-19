//! Sample Docker host behind the demo servers. Actions change its state,
//! so the Containers screen can be tried without a real daemon.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use nem_core::{
    ComposeRef, ContainerAction, ContainerDetail, ContainerState, ContainerStats, ContainerSummary,
    DiskPart, DiskUsage, DockerEvent, FsUsage, HostStats, ImageSummary, LogLine, LogStream,
    LogsQuery, NetworkAttachment, PortMapping, ServerInfo, StatsSnapshot,
};

use crate::{DockerApi, DockerError, MAX_LOG_LINES, check_container_ref};

const MB: u64 = 1024 * 1024;
const GB: u64 = 1024 * MB;
const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

#[derive(Debug, Clone)]
pub struct MockDocker {
    info: ServerInfo,
    /// Shared by clones: a demo server keeps its state across reconnects.
    containers: Arc<Mutex<Vec<ContainerSummary>>>,
    images: Vec<ImageSummary>,
    disk: DiskUsage,
    events: Vec<DockerEvent>,
    host: HostStats,
}

impl MockDocker {
    pub fn new(info: ServerInfo, containers: Vec<ContainerSummary>) -> Self {
        let images = containers
            .iter()
            .map(|c| c.image.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|tag| image(&tag, 120 * MB, 1))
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
            images,
            disk: DiskUsage::default(),
            events: Vec::new(),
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
            }
            ContainerSummary {
                id: fake_id(name),
                name: name.to_owned(),
                image: image.to_owned(),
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
            }
        };

        let shop = |svc| Some(("shop-api", svc, "/srv/shop-api"));
        let mon = |svc| Some(("monitoring", svc, "/opt/monitoring"));
        use ContainerState::*;
        let containers = vec![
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
            image("ghcr.io/nem/shop-api:1.8.2", 412 * MB, 2),
            image("ghcr.io/nem/shop-api:1.8.1", 409 * MB, 0),
            image("redis:7.4-alpine", 41 * MB, 1),
            image("nginx:1.27", 192 * MB, 1),
            image("prom/prometheus:v2.54", 285 * MB, 1),
            image("grafana/grafana:11.2", 468 * MB, 1),
            image("restic/restic:0.17", 38 * MB, 1),
            image("postgres:16", 431 * MB, 0),
            image("node:20-alpine", 135 * MB, 0),
            image("traefik:v3.1", 172 * MB, 0),
            image("n8nio/n8n:1.62", 1_210 * MB, 0),
            image("alpine:3.20", 8 * MB, 0),
            image("busybox:1.36", 4 * MB, 0),
        ];
        for i in 0..5 {
            images.push(image(&format!("<none>:<none>#{i}"), (300 + 40 * i) * MB, 0));
        }

        let mut host = Self::new(info, containers);
        host.images = images;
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
        let ev = |ago: i64, kind: &str, action: &str, name: &str, exit_code| DockerEvent {
            time: now - ago,
            kind: kind.into(),
            action: action.into(),
            name: name.into(),
            exit_code,
        };
        host.events = vec![
            ev(8, "container", "restart", "shop-api-nginx-1", None),
            ev(70, "container", "die", "shop-api-nginx-1", Some(1)),
            ev(23 * 60, "image", "pull", "nginx:1.27", None),
            ev(6 * HOUR, "container", "die", "backup-nightly", Some(1)),
            ev(
                DAY + HOUR,
                "container",
                "start",
                "monitoring-grafana-1",
                None,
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
        Self::new(info, containers)
    }
}

impl MockDocker {
    pub fn container_count(&self) -> u32 {
        self.list().len() as u32
    }

    fn list(&self) -> std::sync::MutexGuard<'_, Vec<ContainerSummary>> {
        self.containers.lock().unwrap_or_else(|e| e.into_inner())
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
            ..self.info.clone()
        })
    }

    async fn list_containers(&self, all: bool) -> Result<Vec<ContainerSummary>, DockerError> {
        Ok(self
            .list()
            .iter()
            .filter(|c| all || c.state.is_running())
            .cloned()
            .collect())
    }

    async fn list_images(&self) -> Result<Vec<ImageSummary>, DockerError> {
        Ok(self.images.clone())
    }

    async fn disk_usage(&self) -> Result<DiskUsage, DockerError> {
        Ok(self.disk)
    }

    async fn recent_events(&self, limit: usize) -> Result<Vec<DockerEvent>, DockerError> {
        Ok(self.events.iter().take(limit).cloned().collect())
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
        }
        Ok(())
    }

    async fn remove_container(
        &self,
        id: &str,
        force: bool,
        _volumes: bool,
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
        Ok(())
    }

    async fn inspect_container(&self, id: &str) -> Result<ContainerDetail, DockerError> {
        let c = self.find(id)?;
        let running = c.state.is_running();
        let project = c.compose.as_ref().map(|r| r.project.clone());
        let network = project
            .as_ref()
            .map(|p| format!("{p}_default"))
            .unwrap_or_else(|| "bridge".into());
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
        Ok(ContainerDetail {
            id: c.id.clone(),
            name: c.name.clone(),
            image: c.image.clone(),
            image_id: format!("sha256:{}", fake_id(&c.image)),
            state: c.state,
            started_at: Some(c.created + 5),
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
            mounts: vec![nem_core::MountInfo {
                kind: "volume".into(),
                name: Some(format!("{}_data", project.as_deref().unwrap_or(&c.name))),
                source: format!("/var/lib/docker/volumes/{}_data/_data", c.name),
                destination: "/data".into(),
                read_only: false,
            }],
            networks: vec![NetworkAttachment {
                name: network,
                ip: running.then(|| "172.20.0.4".to_owned()),
                gateway: Some("172.20.0.1".into()),
                mac: None,
                aliases: c.compose.iter().filter_map(|r| r.service.clone()).collect(),
            }],
            compose: c.compose.clone(),
            memory_limit: c.stats.map(|s| s.mem_limit_bytes),
            cpu_limit: Some(2.0),
            raw,
        })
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
fn image(tag: &str, size: u64, containers: u32) -> ImageSummary {
    let dangling = tag.starts_with("<none>");
    ImageSummary {
        id: format!("sha256:{}", fake_id(tag)),
        tags: if dangling {
            vec!["<none>:<none>".into()]
        } else {
            vec![tag.into()]
        },
        size,
        created: now() - 7 * DAY,
        containers: Some(containers),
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

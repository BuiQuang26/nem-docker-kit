//! Sample Docker host used by the desktop app until the SSH transport exists.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use nem_core::{
    ComposeRef, ContainerState, ContainerSummary, PortMapping, ServerInfo, StatsSnapshot,
};

use crate::{DockerApi, DockerError};

const MB: u64 = 1024 * 1024;
const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

#[derive(Debug, Clone)]
pub struct MockDocker {
    info: ServerInfo,
    containers: Vec<ContainerSummary>,
}

impl MockDocker {
    pub fn new(info: ServerInfo, containers: Vec<ContainerSummary>) -> Self {
        Self { info, containers }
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
        };
        Self::new(info, containers)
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
            images: 3,
        };
        Self::new(info, containers)
    }
}

impl MockDocker {
    pub fn container_count(&self) -> u32 {
        self.containers.len() as u32
    }
}

impl DockerApi for MockDocker {
    async fn server_info(&self) -> Result<ServerInfo, DockerError> {
        Ok(self.info.clone())
    }

    async fn list_containers(&self, all: bool) -> Result<Vec<ContainerSummary>, DockerError> {
        Ok(self
            .containers
            .iter()
            .filter(|c| all || c.state.is_running())
            .cloned()
            .collect())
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
}

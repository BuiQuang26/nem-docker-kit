// Browser-only sample backend for UI work without Tauri. Mirrors
// crates/nem-docker/src/mock.rs and src-tauri/src/state.rs.

import type {
  CommandError,
  ConnectionState,
  ContainerGroup,
  ContainerState,
  ContainerSummary,
  ServerInfo,
  ServerListItem,
  ServerProfile,
} from "./types";

const MB = 1024 * 1024;
const DAY = 86_400;
const now = () => Math.floor(Date.now() / 1000);

function profile(id: string, group: string, host: string, production: boolean): ServerProfile {
  return {
    id,
    name: id,
    group,
    host,
    port: 22,
    user: "deploy",
    auth: { kind: "agent", fingerprint: null },
    proxyJump: null,
    transport: "auto",
    dockerSocket: "/var/run/docker.sock",
    production,
    allowSudo: false,
  };
}

const profiles: ServerProfile[] = [
  profile("prod-api-01", "Production", "10.0.1.12", true),
  profile("prod-db-01", "Production", "10.0.1.20", true),
  profile("prod-worker-02", "Production", "10.0.1.31", true),
  profile("staging-01", "Staging", "10.0.2.10", false),
  profile("nem-lab", "Lab", "192.168.1.50", false),
];

const connections: Record<string, ConnectionState> = {
  "prod-api-01": { state: "connected", latencyMs: 23, transport: "socketForward" },
  "prod-db-01": { state: "connected", latencyMs: 25, transport: "socketForward" },
  "prod-worker-02": { state: "reconnecting", attempt: 2 },
  "staging-01": { state: "connected", latencyMs: 31, transport: "socketForward" },
  "nem-lab": { state: "disconnected" },
};

function c(
  name: string,
  image: string,
  state: ContainerState,
  status: string,
  ageSec: number,
  ports: [number, number | null][],
  compose: [string, string, string] | null,
  stats: [number, number, number] | null,
): ContainerSummary {
  const exit = /^Exited \((\d+)\)/.exec(status);
  return {
    id: name.padEnd(64, "0").replace(/[^0-9a-f]/g, "a").slice(0, 64),
    name,
    image,
    state,
    status,
    exitCode: exit ? Number(exit[1]) : null,
    created: now() - ageSec,
    ports: ports.map(([privatePort, publicPort]) => ({
      ip: publicPort ? "0.0.0.0" : null,
      privatePort,
      publicPort,
      protocol: "tcp",
    })),
    compose: compose ? { project: compose[0], service: compose[1], workingDir: compose[2] } : null,
    stats: stats
      ? { cpuPercent: stats[0], memUsedBytes: stats[1] * MB, memLimitBytes: stats[2] * MB }
      : null,
  };
}

const shop = (s: string): [string, string, string] => ["shop-api", s, "/srv/shop-api"];
const mon = (s: string): [string, string, string] => ["monitoring", s, "/opt/monitoring"];

const apiHost: ContainerSummary[] = [
  c("shop-api-api-1", "ghcr.io/nem/shop-api:1.8.2", "running", "Up 3 days", 3 * DAY, [[80, 8080]], shop("api"), [12.4, 318, 1024]),
  c("shop-api-worker-1", "ghcr.io/nem/shop-api:1.8.2", "running", "Up 3 days", 3 * DAY, [], shop("worker"), [41.0, 512, 1024]),
  c("shop-api-redis-1", "redis:7.4-alpine", "running", "Up 12 days", 12 * DAY, [[6379, null]], shop("redis"), [0.8, 24, 16384]),
  c("shop-api-nginx-1", "nginx:1.27", "restarting", "Restarting (1) 8 seconds ago", 3 * DAY, [[80, 80], [443, 443]], shop("nginx"), null),
  c("monitoring-prometheus-1", "prom/prometheus:v2.54", "running", "Up 3 weeks", 21 * DAY, [[9090, 9090]], mon("prometheus"), [3.1, 410, 16384]),
  c("monitoring-grafana-1", "grafana/grafana:11.2", "running", "Up 3 weeks", 21 * DAY, [[3000, 3000]], mon("grafana"), [1.2, 96, 16384]),
  c("backup-nightly", "restic/restic:0.17", "exited", "Exited (1) 6 hours ago", 30 * DAY, [], null, null),
];

const smallHost = (prefix: string) => [
  c(`${prefix}-app-1`, "nginx:1.27", "running", "Up 2 days", 2 * DAY, [[80, 80]], null, [0.4, 18, 4096]),
];

const hosts: Record<string, { info: ServerInfo; containers: ContainerSummary[] }> = {
  "prod-api-01": {
    info: { dockerVersion: "27.3.1", apiVersion: "1.47", os: "Ubuntu 24.04", composeVersion: "2.29.7", containersTotal: 7, containersRunning: 5, images: 18 },
    containers: apiHost,
  },
  "prod-db-01": {
    info: { dockerVersion: "26.1.4", apiVersion: "1.45", os: "Debian 12", composeVersion: "2.27.1", containersTotal: 1, containersRunning: 1, images: 3 },
    containers: smallHost("prod-db"),
  },
  "staging-01": {
    info: { dockerVersion: "26.1.4", apiVersion: "1.45", os: "Debian 12", composeVersion: "2.27.1", containersTotal: 1, containersRunning: 1, images: 3 },
    containers: smallHost("staging"),
  },
};

function groupByCompose(containers: ContainerSummary[]): ContainerGroup[] {
  const projects = new Map<string, ContainerSummary[]>();
  const standalone: ContainerSummary[] = [];
  for (const ct of containers) {
    if (ct.compose) {
      const list = projects.get(ct.compose.project) ?? [];
      list.push(ct);
      projects.set(ct.compose.project, list);
    } else {
      standalone.push(ct);
    }
  }
  const make = (project: string | null, cs: ContainerSummary[]): ContainerGroup => {
    cs.sort((a, b) => a.name.localeCompare(b.name));
    return {
      project,
      workingDir: cs.find((x) => x.compose?.workingDir)?.compose?.workingDir ?? null,
      running: cs.filter((x) => x.state === "running").length,
      containers: cs,
    };
  };
  const groups = [...projects.keys()].sort().map((p) => make(p, projects.get(p)!));
  if (standalone.length) groups.push(make(null, standalone));
  return groups;
}

const fail = (code: string, message: string): CommandError => ({ code, message });

export async function mockInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  await new Promise((r) => setTimeout(r, 120)); // feel a little like a network
  const id = args?.serverId as string | undefined;
  const p = profiles.find((x) => x.id === id);

  switch (cmd) {
    case "list_servers":
      return profiles.map<ServerListItem>((pr) => ({
        profile: pr,
        connection: connections[pr.id] ?? { state: "disconnected" },
        containerCount: hosts[pr.id]?.info.containersTotal ?? null,
      })) as T;
    case "server_overview":
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      return {
        profile: p,
        address: `${p.user}@${p.host}:${p.port}`,
        connection: connections[p.id],
        info: hosts[p.id]?.info ?? null,
      } as T;
    case "list_container_groups":
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      if (!hosts[p.id]) throw fail("notConnected", `server ${id} is not connected`);
      return groupByCompose([...hosts[p.id].containers]) as T;
    default:
      throw fail("unknownCommand", cmd);
  }
}

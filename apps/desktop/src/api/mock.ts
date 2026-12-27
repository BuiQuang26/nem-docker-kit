// Browser-only sample backend for UI work without Tauri. Mirrors
// crates/nem-docker/src/mock.rs and src-tauri/src/state.rs.

import type {
  AgentKey,
  CommandError,
  ComposeAction,
  ComposeCheck,
  ComposeFile,
  ComposeFileKind,
  ComposeProject,
  ComposeRun,
  ComposeSave,
  ComposeSaved,
  ConnectionState,
  ContainerAction,
  ContainerDetail,
  ContainerGroup,
  ContainerRun,
  ContainerStats,
  ContainerState,
  ContainerSummary,
  DiskUsage,
  DockerEvent,
  EventStoreStatus,
  EventsPage,
  EventsQuery,
  HostStats,
  ImageDetail,
  ImageLayer,
  ImageSummary,
  ImagesRemoved,
  LogLine,
  LogsQuery,
  NetworkConnect,
  NetworkCreate,
  NetworkDetail,
  NetworkSummary,
  NetworksRemoved,
  ServerInfo,
  ProbeReport,
  PullResult,
  PortForward,
  PortForwardView,
  RegistryLogin,
  RunResult,
  ServerInput,
  ServerListItem,
  ServerProfile,
  SshConfigHost,
  VolumeCreate,
  VolumeDetail,
  VolumeSummary,
  VolumeUsage,
  VolumesRemoved,
} from "./types";
import { mockList, mockRead } from "./mockFiles";
import { registryOf } from "../lib/images";
import { cidrContains, isBlockStart, isValidAlias, isValidNetworkName, parseCidr, parseIp } from "../lib/networks";

const MB = 1024 * 1024;
const GB = 1024 * MB;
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

const builtinIds = new Set(profiles.map((p) => p.id));
const knownHosts: Record<string, string> = {};
const savedSecrets = new Map<string, "keychain" | "session">();
const MOCK_HOST_KEY = "SHA256:7fQeLr2mN0pZcX4vB8yT1uW6sA9dK3hJ5gF0eRqKd0w";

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
    imageId: imageIdOf(image),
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
    compose: compose
      ? {
          project: compose[0],
          service: compose[1],
          workingDir: compose[2],
          configFiles: [`${compose[2]}/${compose[0] === "shop-api" ? "docker-compose.yml" : "compose.yml"}`],
        }
      : null,
    stats: stats
      ? { cpuPercent: stats[0], memUsedBytes: stats[1] * MB, memLimitBytes: stats[2] * MB }
      : null,
    volumes: [],
    networks: [],
  };
}

/** Sets the volumes a sample container mounts: [name, path, readOnly]. */
function mount(ct: ContainerSummary, ...list: [string, string, boolean?][]): ContainerSummary {
  ct.volumes = list.map(([name, destination, readOnly]) => ({ name, destination, readOnly: !!readOnly }));
  return ct;
}

const anonName = (n: string) => fakeHex(`anon-${n}`);

const shop = (s: string): [string, string, string] => ["shop-api", s, "/srv/shop-api"];
const mon = (s: string): [string, string, string] => ["monitoring", s, "/opt/monitoring"];

const apiHost: ContainerSummary[] = [
  mount(
    c("shop-api-api-1", "ghcr.io/nem/shop-api:1.8.2", "running", "Up 3 days", 3 * DAY, [[80, 8080]], shop("api"), [12.4, 318, 1024]),
    ["shop-api_uploads", "/app/uploads"],
  ),
  mount(
    c("shop-api-worker-1", "ghcr.io/nem/shop-api:1.8.2", "running", "Up 3 days", 3 * DAY, [], shop("worker"), [41.0, 512, 1024]),
    ["shop-api_uploads", "/app/uploads", true],
  ),
  mount(
    c("shop-api-redis-1", "redis:7.4-alpine", "running", "Up 12 days", 12 * DAY, [[6379, null]], shop("redis"), [0.8, 24, 16384]),
    ["shop-api_redis-data", "/data"],
  ),
  mount(
    c("shop-api-nginx-1", "nginx:1.27", "restarting", "Restarting (1) 8 seconds ago", 3 * DAY, [[80, 80], [443, 443]], shop("nginx"), null),
    [anonName("nginx"), "/var/cache/nginx"],
  ),
  mount(
    c("monitoring-prometheus-1", "prom/prometheus:v2.54", "running", "Up 3 weeks", 21 * DAY, [[9090, 9090]], mon("prometheus"), [3.1, 410, 16384]),
    ["monitoring_prometheus-data", "/prometheus"],
  ),
  mount(
    c("monitoring-grafana-1", "grafana/grafana:11.2", "running", "Up 3 weeks", 21 * DAY, [[3000, 3000]], mon("grafana"), [1.2, 96, 16384]),
    ["monitoring_grafana-data", "/var/lib/grafana"],
  ),
  mount(
    c("backup-nightly", "restic/restic:0.17", "exited", "Exited (1) 6 hours ago", 30 * DAY, [], null, null),
    ["restic-cache", "/root/.cache/restic"],
  ),
];

const smallHost = (prefix: string) => [
  mount(
    c(`${prefix}-app-1`, "nginx:1.27", "running", "Up 2 days", 2 * DAY, [[80, 80]], null, [0.4, 18, 4096]),
    [`${prefix}_html`, "/usr/share/nginx/html", true],
  ),
];

const hosts: Record<string, { info: ServerInfo; containers: ContainerSummary[] }> = {
  "prod-api-01": {
    info: { dockerVersion: "27.3.1", apiVersion: "1.47", os: "Ubuntu 24.04", composeVersion: "2.29.7", containersTotal: 7, containersRunning: 5, images: 18, ncpu: 8, memTotal: 16 * GB, dockerRootDir: "/var/lib/docker" },
    containers: apiHost,
  },
  "prod-db-01": {
    info: { dockerVersion: "26.1.4", apiVersion: "1.45", os: "Debian 12", composeVersion: "2.27.1", containersTotal: 1, containersRunning: 1, images: 1, ncpu: 2, memTotal: 4 * GB, dockerRootDir: "/var/lib/docker" },
    containers: smallHost("prod-db"),
  },
  "staging-01": {
    info: { dockerVersion: "26.1.4", apiVersion: "1.45", os: "Debian 12", composeVersion: "2.27.1", containersTotal: 1, containersRunning: 1, images: 1, ncpu: 2, memTotal: 4 * GB, dockerRootDir: "/var/lib/docker" },
    containers: smallHost("staging"),
  },
};

/** Deterministic 64-hex-char id (FNV-1a, repeated), like the Rust mock. */
function fakeHex(name: string): string {
  let h = 0x811c9dc5;
  let out = "";
  while (out.length < 64) {
    for (let i = 0; i < name.length; i++) {
      h ^= name.charCodeAt(i);
      h = Math.imul(h, 0x01000193) >>> 0;
    }
    out += h.toString(16).padStart(8, "0");
  }
  return out.slice(0, 64);
}

function imageIdOf(tag: string): string {
  return `sha256:${fakeHex(tag)}`;
}

/** A sample image; names like `<none>#2` stand for dangling images. */
function image(tag: string, sizeMb: number, ageDays?: number): ImageSummary {
  const dangling = tag.startsWith("<none>");
  return {
    id: imageIdOf(tag),
    tags: dangling ? ["<none>:<none>"] : [tag],
    size: sizeMb * MB,
    created: now() - (ageDays ?? 2 + (parseInt(fakeHex(tag).slice(2, 4), 16) % 40)) * DAY,
    containers: null,
  };
}

const apiImages = (): ImageSummary[] => {
  const list = [
    image("ghcr.io/nem/shop-api:1.8.2", 412, 3),
    image("ghcr.io/nem/shop-api:1.8.1", 409, 10),
    image("redis:7.4-alpine", 41),
    image("nginx:1.27", 192),
    image("prom/prometheus:v2.54", 285),
    image("grafana/grafana:11.2", 468),
    image("restic/restic:0.17", 38),
    image("postgres:16", 431),
    image("node:20-alpine", 135),
    image("traefik:v3.1", 172),
    image("n8nio/n8n:1.62", 1210),
    image("alpine:3.20", 8),
    image("busybox:1.36", 4),
    ...[0, 1, 2, 3, 4].map((i) => image(`<none>#${i}`, 300 + 40 * i)),
  ];
  list[11].tags.push("alpine:latest");
  return list;
};

const apiDisk: DiskUsage = {
  images: { count: 18, size: 6660 * MB, reclaimable: 2300 * MB },
  containers: { count: 7, size: 1180 * MB, reclaimable: 120 * MB },
  volumes: { count: 9, size: 15140 * MB, reclaimable: 0 },
  buildCache: { count: 64, size: 3650 * MB, reclaimable: 3650 * MB },
};

const containerIdOf = (name: string) => name.padEnd(64, "0").replace(/[^0-9a-f]/g, "a").slice(0, 64);

const ev = (
  ago: number,
  kind: string,
  action: string,
  name: string,
  opts: {
    actorId?: string;
    exitCode?: number | null;
    attributes?: Record<string, string>;
  } = {},
): DockerEvent => {
  const time = now() - ago;
  const exitCode = opts.exitCode ?? null;
  const attributes: Record<string, string> = { ...(opts.attributes ?? {}) };
  if (exitCode != null) attributes.exitCode = String(exitCode);
  return {
    time,
    timeNano: `${time}000000000`,
    kind,
    action,
    actorId: opts.actorId ?? (kind === "container" ? containerIdOf(name) : name),
    name,
    exitCode,
    attributes,
  };
};

const apiEvents = (): DockerEvent[] => [
  ev(8, "container", "restart", "shop-api-nginx-1", {
    attributes: {
      image: "nginx:1.27",
      "com.docker.compose.project": "shop-api",
      "com.docker.compose.service": "nginx",
    },
  }),
  ev(70, "container", "die", "shop-api-nginx-1", {
    exitCode: 1,
    attributes: {
      image: "nginx:1.27",
      "com.docker.compose.project": "shop-api",
      "com.docker.compose.service": "nginx",
    },
  }),
  ev(74, "container", "health_status: unhealthy", "shop-api-nginx-1", {
    attributes: {
      image: "nginx:1.27",
      "com.docker.compose.project": "shop-api",
      "com.docker.compose.service": "nginx",
    },
  }),
  ev(4 * 60, "container", "exec_start: /bin/sh -c wget -qO- http://127.0.0.1/health", "shop-api-api-1", {
    attributes: {
      image: "ghcr.io/nem/shop-api:1.8.2",
      "com.docker.compose.project": "shop-api",
      "com.docker.compose.service": "api",
    },
  }),
  ev(23 * 60, "image", "pull", "nginx:1.27", {
    actorId: "nginx:1.27",
  }),
  ev(38 * 60, "network", "connect", "shop-api_default", {
    actorId: fakeHex("net:shop-api_default"),
    attributes: {
      container: "shop-api-worker-1",
      type: "bridge",
    },
  }),
  ev(52 * 60, "volume", "mount", "shop-api_uploads", {
    actorId: "shop-api_uploads",
    attributes: {
      container: "shop-api-api-1",
      destination: "/app/uploads",
      driver: "local",
      "read/write": "true",
    },
  }),
  ev(2 * 3600, "container", "oom", "shop-api-worker-1", {
    attributes: {
      image: "ghcr.io/nem/shop-api:1.8.2",
      "com.docker.compose.project": "shop-api",
      "com.docker.compose.service": "worker",
    },
  }),
  ev(4 * 3600, "container", "health_status: healthy", "shop-api-redis-1", {
    attributes: {
      image: "redis:7.4-alpine",
      "com.docker.compose.project": "shop-api",
      "com.docker.compose.service": "redis",
    },
  }),
  ev(6 * 3600, "container", "die", "backup-nightly", {
    exitCode: 1,
    attributes: {
      image: "alpine:3.20",
    },
  }),
  ev(14 * 3600, "network", "create", "proxy", {
    actorId: fakeHex("net:proxy"),
    attributes: {
      type: "bridge",
    },
  }),
  ev(18 * 3600, "volume", "create", "shop-api_redis-data", {
    actorId: "shop-api_redis-data",
    attributes: {
      driver: "local",
    },
  }),
  ev(DAY + 3600, "container", "start", "monitoring-grafana-1", {
    attributes: {
      image: "grafana/grafana:11.2",
      "com.docker.compose.project": "monitoring",
      "com.docker.compose.service": "grafana",
    },
  }),
  ev(DAY + 2 * 3600, "daemon", "reload", "dockerd", {
    actorId: "dockerd",
    attributes: {
      "max-concurrent-downloads": "3",
      "log-driver": "json-file",
    },
  }),
];

const eventStore: Record<string, DockerEvent[]> = {};

function eventsOf(id: string): DockerEvent[] {
  eventStore[id] ??=
    id === "prod-api-01"
      ? apiEvents()
      : (hosts[id]?.containers ?? []).map((ct, idx) =>
          ev((idx + 1) * 1800, "container", "start", ct.name, {
            actorId: ct.id,
            attributes: { image: ct.image },
          }),
        );
  return eventStore[id];
}

function recordMockEvent(
  serverId: string,
  kind: string,
  action: string,
  name: string,
  opts: { actorId?: string; exitCode?: number | null; attributes?: Record<string, string> } = {},
) {
  const t = now();
  const exitCode = opts.exitCode ?? null;
  const attributes: Record<string, string> = { ...(opts.attributes ?? {}) };
  if (exitCode != null) attributes.exitCode = String(exitCode);
  const item: DockerEvent = {
    time: t,
    timeNano: `${Date.now()}000000`,
    kind,
    action,
    actorId: opts.actorId ?? name,
    name,
    exitCode,
    attributes,
  };
  const list = eventsOf(serverId);
  list.unshift(item);
  if (list.length > 500) list.length = 500;
}

const OVERVIEW_EVENTS = new Set([
  "create",
  "start",
  "restart",
  "die",
  "oom",
  "health_status",
  "pause",
  "unpause",
  "destroy",
  "pull",
  "delete",
]);

function isNoisyEvent(action: string): boolean {
  return (
    action.startsWith("exec_") ||
    action === "attach" ||
    action === "detach" ||
    action === "resize" ||
    action === "top" ||
    action === "copy" ||
    action === "archive-path" ||
    action === "extract-to-dir"
  );
}

/** Servers with the recorder (`true`), or only its volume (`false`). */
const recorders: Record<string, boolean> = {};

const recorderStatus = (serverId: string): EventStoreStatus => ({
  state: recorders[serverId] ? "recording" : "missing",
  hasVolume: serverId in recorders,
  error: null,
});

const UNSTORED = new Set(["kill", "mount", "unmount", "connect", "disconnect"]);

function listMockEvents(serverId: string, query: EventsQuery = {}): EventsPage {
  const current = now();
  if (query.stored) {
    if (!recorders[serverId]) throw fail("noEventStore", "the event store is not installed on this server");
    const since = query.since ?? (query.windowSecs != null ? current - query.windowSecs : 0);
    const events = eventsOf(serverId).filter(
      (e) =>
        e.time >= since &&
        !isNoisyEvent(e.action) &&
        !UNSTORED.has(e.action) &&
        (query.afterNano == null || e.timeNano == null || BigInt(e.timeNano) > BigInt(query.afterNano)),
    );
    return { events: events.slice(0, 1000), serverTime: current, truncated: false, hiddenNoisy: 0 };
  }
  const maxWin = 7 * DAY;
  const since =
    query.since != null
      ? Math.max(current - maxWin, Math.min(query.since, current))
      : current - Math.max(60, Math.min(query.windowSecs ?? 3600, maxWin));
  const kinds =
    query.kinds && query.kinds.length > 0
      ? new Set(query.kinds)
      : new Set(["container", "image", "volume", "network", "daemon"]);
  const limit = Math.max(1, Math.min(query.limit ?? 500, 500));
  const base = eventsOf(serverId)
    .filter((e) => e.time >= since && e.time <= current)
    .filter((e) => kinds.has(e.kind))
    .filter((e) =>
      query.afterNano == null
        ? true
        : e.timeNano != null
          ? BigInt(e.timeNano) > BigInt(query.afterNano)
          : e.time > since,
    );
  const matched = query.includeNoisy ? base : base.filter((e) => !isNoisyEvent(e.action));
  const hiddenNoisy = base.length - matched.length;
  return {
    events: matched.slice(0, limit).map((e) => ({ ...e, attributes: { ...e.attributes } })),
    serverTime: current,
    truncated: matched.length > limit,
    hiddenNoisy,
  };
}

/** CPU wanders a little on each poll so the meter visibly updates. */
function hostStats(id: string): HostStats {
  const info = hosts[id]?.info;
  const big = id === "prod-api-01";
  const total = info?.memTotal ?? 4 * GB;
  return {
    cpuPercent: Math.round((big ? 30 : 3) + Math.random() * 8),
    memTotal: total,
    memUsed: big ? 9800 * MB : total / 4,
    disk: big
      ? { path: "/var/lib/docker", mount: "/", total: 200 * GB, used: 71 * GB }
      : { path: "/var/lib/docker", mount: "/", total: 40 * GB, used: 6 * GB },
  };
}

const imageStore: Record<string, ImageSummary[]> = {};

/** The host's images (kept, so pulls and removals stick). */
function storeOf(id: string): ImageSummary[] {
  imageStore[id] ??=
    id === "prod-api-01"
      ? apiImages()
      : [...new Set(hosts[id].containers.map((x) => x.image))].map((tag) => image(tag, 120));
  return imageStore[id];
}

function imagesOf(id: string): ImageSummary[] {
  const containers = hosts[id].containers;
  return storeOf(id).map((i) => ({
    ...i,
    tags: [...i.tags],
    containers: containers.filter((c) => c.imageId === i.id).length,
  }));
}

function withDefaultTag(ref: string): string {
  const last = ref.split("/").pop() ?? ref;
  return last.includes(":") || ref.includes("@") ? ref : `${ref}:latest`;
}

const IMAGE_REF = /^(?![/\-.:@])(?!.*\.\.)(?!.*\/\/)[A-Za-z0-9_.\-/:@]{1,512}(?<![/:@])$/;

function findImage(id: string, ref: string): ImageSummary {
  if (!IMAGE_REF.test(ref)) throw fail("docker", `invalid image reference "${ref}"`);
  const tag = withDefaultTag(ref);
  const short = ref.replace(/^sha256:/, "");
  const found = storeOf(id).find(
    (i) =>
      i.tags.includes(tag) ||
      i.tags.includes(ref) ||
      i.id === ref ||
      (short.length >= 4 && i.id.slice(7).startsWith(short)),
  );
  if (!found) throw fail("dockerNotFound", `No such image: ${ref}`);
  return found;
}

const BUSY_STATES: ContainerState[] = ["running", "restarting", "paused"];

function removeImage(id: string, ref: string, force: boolean): ImagesRemoved {
  const target = findImage(id, ref);
  const tag = withDefaultTag(ref);
  const store = storeOf(id);
  if (target.tags.includes(tag) && target.tags.length > 1 && !force) {
    target.tags = target.tags.filter((t) => t !== tag);
    return { untagged: [tag], deleted: [], spaceReclaimed: 0 };
  }
  const users = hosts[id].containers.filter((c) => c.imageId === target.id);
  const busy = users.find((c) => BUSY_STATES.includes(c.state));
  if (busy)
    throw fail(
      "dockerConflict",
      `conflict: unable to delete ${ref} (cannot be forced) - image is being used by running container ${busy.id.slice(0, 12)}`,
    );
  if (users.length > 0 && !force)
    throw fail(
      "dockerConflict",
      `conflict: unable to remove repository reference "${ref}" (must force) - container ${users[0].id.slice(0, 12)} is using its referenced image ${target.id.slice(7, 19)}`,
    );
  store.splice(store.indexOf(target), 1);
  return {
    untagged: target.tags.filter((t) => !t.startsWith("<none>")),
    deleted: [target.id],
    spaceReclaimed: 0,
  };
}

function pruneImages(id: string, all: boolean): ImagesRemoved {
  const used = new Set(hosts[id].containers.map((c) => c.imageId));
  const out: ImagesRemoved = { untagged: [], deleted: [], spaceReclaimed: 0 };
  imageStore[id] = storeOf(id).filter((i) => {
    const dangling = i.tags.every((t) => t === "<none>:<none>");
    const gone = !used.has(i.id) && (all || dangling);
    if (gone) {
      out.untagged.push(...i.tags.filter((t) => !t.startsWith("<none>")));
      out.deleted.push(i.id);
      out.spaceReclaimed += i.size;
    }
    return !gone;
  });
  return out;
}

let forwards: PortForward[] = [];

/** Local port 9999 is "taken"; port 1 of any target refuses. */
function forwardView(f: PortForward): PortForwardView {
  const conn = connections[f.serverId]?.state;
  const up = conn === "connected" || conn === "reconnecting";
  const state = !f.enabled ? "off" : !up ? "waiting" : f.localPort === 9999 ? "failed" : "listening";
  const error =
    state === "failed"
      ? { code: "portInUse", message: "address already in use" }
      : state === "listening" && f.target.port === 1
        ? { code: "forwardTarget", message: "the server cannot reach it" }
        : null;
  return { ...f, state, connections: state === "listening" && !error ? f.id % 3 : 0, error };
}

/** Registry logins per server; any works but the password "wrong". */
const registryLogins: Record<string, RegistryLogin[]> = {};

async function registryLogin(id: string, args: Record<string, unknown>): Promise<RegistryLogin> {
  await new Promise((r) => setTimeout(r, 600));
  const registry = registryOf(`${(args.registry as string).trim().replace(/^https?:\/\//, "").replace(/\/.*$/, "")}/x`);
  if (args.password === "wrong") throw fail("registryLoginFailed", "unauthorized: incorrect username or password");
  const login = { registry, username: (args.username as string).trim(), saved: args.save as boolean };
  registryLogins[id] = [...(registryLogins[id] ?? []).filter((l) => l.registry !== registry), login].sort((a, b) =>
    a.registry.localeCompare(b.registry),
  );
  return login;
}

async function pullImage(id: string, raw: string): Promise<PullResult> {
  const ref = withDefaultTag(raw.trim());
  if (!IMAGE_REF.test(ref)) throw fail("docker", `invalid image reference "${raw}"`);
  await new Promise((r) => setTimeout(r, 1500)); // registries are slow
  if (ref.endsWith(":nope") || ref.includes("does-not-exist"))
    throw fail("dockerNotFound", `manifest for ${ref} not found: manifest unknown`);
  if (ref.includes("private") && !registryLogins[id]?.some((l) => l.registry === registryOf(ref)))
    throw fail(
      "registryAuth",
      `pull access denied for ${ref}, repository does not exist or may require 'docker login'`,
    );
  const store = storeOf(id);
  if (store.some((i) => i.tags.includes(ref)))
    return { reference: ref, status: `Status: Image is up to date for ${ref}`, upToDate: true };
  store.unshift(image(ref, 20 + (parseInt(fakeHex(ref).slice(0, 2), 16) % 200), 3));
  return { reference: ref, status: `Status: Downloaded newer image for ${ref}`, upToDate: false };
}

/** Inspect data for a sample image: its config is guessed from the name. */
function imageDetailOf(i: ImageSummary): ImageDetail {
  const tag = i.tags.find((t) => !t.startsWith("<none>"));
  const repo = tag ? tag.slice(0, tag.lastIndexOf(":")) : "";
  const name = repo.split("/").pop() ?? "";
  const known: Record<string, [string[], string[], string[]]> = {
    nginx: [["/docker-entrypoint.sh"], ["nginx", "-g", "daemon off;"], ["80/tcp"]],
    redis: [["docker-entrypoint.sh"], ["redis-server"], ["6379/tcp"]],
    postgres: [["docker-entrypoint.sh"], ["postgres"], ["5432/tcp"]],
    prometheus: [["/bin/prometheus"], ["--config.file=/etc/prometheus/prometheus.yml"], ["9090/tcp"]],
    grafana: [["/run.sh"], [], ["3000/tcp"]],
    "shop-api": [[], ["node", "dist/server.js"], ["80/tcp"]],
  };
  const [entrypoint, cmd, ports] = known[name] ?? [[], ["/bin/sh"], []];
  const base = Math.round(i.size * 0.55);
  const deps = Math.round(i.size * 0.35);
  const step = (ago: number, createdBy: string, size: number): ImageLayer => ({
    created: i.created - ago,
    createdBy,
    size,
    comment: size > 0 ? "buildkit.dockerfile.v0" : null,
  });
  const app = name === "shop-api";
  return {
    id: i.id,
    tags: i.tags.filter((t) => !t.startsWith("<none>")),
    digests: tag ? [`${repo}@sha256:${fakeHex(repo)}`] : [],
    created: i.created,
    size: i.size,
    platform: "linux/amd64",
    author: null,
    entrypoint,
    cmd,
    workingDir: app ? "/app" : null,
    user: app ? "node" : null,
    env: [
      "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
      `${(name || "APP").toUpperCase().replace(/-/g, "_")}_VERSION=1.0`,
      ...(app ? ["NPM_TOKEN=npm_sample-token-baked-into-image"] : []),
    ],
    exposedPorts: ports,
    volumes: name === "postgres" ? ["/var/lib/postgresql/data"] : [],
    labels: {
      ...(app ? { "org.opencontainers.image.source": "https://github.com/nem/shop-api" } : {}),
      "org.opencontainers.image.created": new Date(i.created * 1000).toISOString(),
    },
    layerCount: 3,
    history: [
      step(0, `CMD ${JSON.stringify(cmd)}`, 0),
      step(0, `ENTRYPOINT ${JSON.stringify(entrypoint)}`, 0),
      step(0, `EXPOSE map[${ports.map((p) => `${p}:{}`).join(" ")}]`, 0),
      step(10, "COPY . /app # buildkit", i.size - base - deps),
      step(
        60,
        "RUN /bin/sh -c apt-get update && apt-get install -y --no-install-recommends ca-certificates curl # buildkit",
        deps,
      ),
      step(120, "ENV PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", 0),
      step(9 * DAY, "ADD file:5d7b2a in /", base),
    ],
    raw: JSON.stringify({ Id: i.id, RepoTags: i.tags, Size: i.size, Note: "sample data" }, null, 2),
  };
}

function volumeDisk(id: string) {
  const vols = volumeStoreOf(id);
  const unused = vols.filter((v) => volumeUsers(id, v.volume.name).length === 0);
  return {
    count: vols.length,
    size: vols.reduce((n, v) => n + v.size, 0),
    reclaimable: unused.reduce((n, v) => n + v.size, 0),
  };
}

function diskOf(id: string): DiskUsage {
  if (id === "prod-api-01") return { ...apiDisk, volumes: volumeDisk(id) };
  const imgs = imagesOf(id);
  const size = imgs.reduce((n, i) => n + i.size, 0);
  return {
    images: { count: imgs.length, size, reclaimable: 0 },
    containers: { count: hosts[id].containers.length, size: 2 * MB, reclaimable: 0 },
    volumes: volumeDisk(id),
    buildCache: { count: 0, size: 0, reclaimable: 0 },
  };
}

// ----- volumes -----

interface MockVolume {
  volume: VolumeSummary;
  options: Record<string, string>;
  size: number;
}

const ANON_LABEL = "com.docker.volume.anonymous";
const VOLUME_NAME = /^[A-Za-z0-9][A-Za-z0-9_.-]{1,254}$/;

function mockVolume(name: string, labels: Record<string, string>, size: number, ageDays: number): MockVolume {
  return {
    volume: {
      name,
      driver: "local",
      mountpoint: `/var/lib/docker/volumes/${name}/_data`,
      created: now() - ageDays * DAY,
      scope: "local",
      labels,
      composeProject: labels["com.docker.compose.project"] ?? null,
      anonymous: ANON_LABEL in labels || /^[0-9a-f]{64}$/.test(name),
    },
    options: {},
    size,
  };
}

const named = (name: string, project: string | null, sizeMb: number, ageDays: number) =>
  mockVolume(
    name,
    project
      ? { "com.docker.compose.project": project, "com.docker.compose.volume": name.replace(`${project}_`, "") }
      : {},
    sizeMb * MB,
    ageDays,
  );
const anonymous = (n: string, sizeMb: number, ageDays: number) =>
  mockVolume(anonName(n), { [ANON_LABEL]: "" }, sizeMb * MB, ageDays);

const volumeStore: Record<string, MockVolume[]> = {};

function volumeStoreOf(id: string): MockVolume[] {
  volumeStore[id] ??=
    id === "prod-api-01"
      ? [
          named("shop-api_uploads", "shop-api", 3270, 40),
          named("shop-api_redis-data", "shop-api", 182, 40),
          named("monitoring_prometheus-data", "monitoring", 8610, 90),
          named("monitoring_grafana-data", "monitoring", 96, 90),
          named("restic-cache", null, 1140, 60),
          named("pgdata-old", null, 2150, 120),
          anonymous("nginx", 12, 3),
          anonymous("build-1", 640, 25),
          anonymous("build-2", 4, 25),
        ]
      : hosts[id].containers.flatMap((ct) => ct.volumes.map((m) => named(m.name, null, 24, 30)));
  return volumeStore[id];
}

function volumeUsers(id: string, name: string): ContainerSummary[] {
  return hosts[id].containers.filter((ct) => ct.volumes.some((m) => m.name === name));
}

function findVolume(id: string, name: string): MockVolume {
  if (!VOLUME_NAME.test(name)) throw fail("docker", `invalid volume name "${name}"`);
  const found = volumeStoreOf(id).find((v) => v.volume.name === name);
  if (!found) throw fail("dockerNotFound", `get ${name}: no such volume`);
  return found;
}

function volumeDetailOf(v: MockVolume): VolumeDetail {
  return {
    ...v.volume,
    labels: { ...v.volume.labels },
    options: { ...v.options },
    raw: JSON.stringify(
      {
        Name: v.volume.name,
        Driver: v.volume.driver,
        Mountpoint: v.volume.mountpoint,
        CreatedAt: new Date(v.volume.created * 1000).toISOString(),
        Labels: v.volume.labels,
        Options: v.options,
        Scope: v.volume.scope,
        Note: "sample data",
      },
      null,
      2,
    ),
  };
}

function createVolume(id: string, spec: VolumeCreate): VolumeDetail {
  const name = spec.name?.trim() || null;
  const driver = spec.driver?.trim() || "local";
  if (name && !VOLUME_NAME.test(name)) {
    throw fail("invalid", `invalid volume name "${name}"`, { field: "name" });
  }
  if (driver !== "local")
    throw fail("dockerNotFound", `create ${name ?? ""}: error looking up volume plugin ${driver}: plugin "${driver}" not found`);
  const store = volumeStoreOf(id);
  const existing = name && store.find((v) => v.volume.name === name);
  if (existing) return volumeDetailOf(existing);
  const v = mockVolume(name ?? fakeHex(`new-${Date.now()}`), { ...spec.labels }, 0, 0);
  v.options = { ...spec.driverOpts };
  store.unshift(v);
  return volumeDetailOf(v);
}

function removeVolume(id: string, name: string) {
  findVolume(id, name);
  const users = volumeUsers(id, name);
  if (users.length > 0)
    throw fail("dockerConflict", `remove ${name}: volume is in use - [${users.map((u) => u.id).join(", ")}]`);
  volumeStore[id] = volumeStoreOf(id).filter((v) => v.volume.name !== name);
}

function pruneVolumes(id: string, all: boolean): VolumesRemoved {
  const used = new Set(hosts[id].containers.flatMap((ct) => ct.volumes.map((m) => m.name)));
  const out: VolumesRemoved = { deleted: [], spaceReclaimed: 0 };
  volumeStore[id] = volumeStoreOf(id).filter((v) => {
    const gone = !used.has(v.volume.name) && (all || v.volume.anonymous);
    if (gone) {
      out.deleted.push(v.volume.name);
      out.spaceReclaimed += v.size;
    }
    return !gone;
  });
  return out;
}

// ----- networks -----

interface MockNetwork {
  network: NetworkSummary;
  options: Record<string, string>;
}

const ACTIVE = new Set(["running", "paused", "restarting"]);

function ipv4ToString(v: bigint): string {
  return [24n, 16n, 8n, 0n].map((s) => String((v >> s) & 255n)).join(".");
}

function mockNetwork(
  name: string,
  driver: string,
  subnet: string | null,
  ageDays: number,
  extra: Partial<NetworkSummary> = {},
): MockNetwork {
  const c = subnet ? parseCidr(subnet) : null;
  const project = extra.composeProject ?? null;
  const labels: Record<string, string> = project
    ? { "com.docker.compose.project": project, "com.docker.compose.network": name.replace(`${project}_`, "") }
    : {};
  const id = fakeHex(`net-${name}`);
  return {
    network: {
      id,
      name,
      driver,
      scope: "local",
      created: now() - ageDays * DAY,
      internal: false,
      attachable: false,
      ipv6: false,
      pools: subnet ? [{ subnet, gateway: c ? ipv4ToString(c.ip.value + 1n) : null, ipRange: null }] : [],
      labels,
      composeProject: project,
      builtin: ["bridge", "host", "none"].includes(name),
      ...extra,
      ...(extra.labels ? { labels: { ...labels, ...extra.labels } } : {}),
    },
    options: driver === "bridge" ? { "com.docker.network.bridge.name": name === "bridge" ? "docker0" : `br-${id.slice(0, 12)}` } : {},
  };
}

const predefinedNetworks = () => [
  mockNetwork("bridge", "bridge", "172.17.0.0/16", 30),
  mockNetwork("host", "host", null, 30),
  mockNetwork("none", "null", null, 30),
];

const networkStore: Record<string, MockNetwork[]> = {};

/** Gives `ct` the next free address of `n` (kept while stopped, shown while up). */
function joinNetwork(id: string, ct: ContainerSummary, n: MockNetwork, ip?: string) {
  const taken = new Set(
    hosts[id].containers.flatMap((x) => x.networks.filter((l) => l.networkId === n.network.id).map((l) => l.ip)),
  );
  const c = n.network.pools[0]?.subnet ? parseCidr(n.network.pools[0].subnet) : null;
  let addr = ip ?? null;
  for (let k = 2n; !addr && c && k < 250n; k++) {
    const a = ipv4ToString(c.ip.value + k);
    if (!taken.has(a)) addr = a;
  }
  ct.networks.push({ name: n.network.name, networkId: n.network.id, ip: addr });
}

function networkStoreOf(id: string): MockNetwork[] {
  if (networkStore[id]) return networkStore[id];
  const store = predefinedNetworks();
  networkStore[id] = store;
  const byName = (name: string) => store.find((n) => n.network.name === name)!;
  if (id === "prod-api-01") {
    store.push(
      mockNetwork("shop-api_default", "bridge", "172.20.0.0/16", 40, { composeProject: "shop-api" }),
      mockNetwork("monitoring_default", "bridge", "172.21.0.0/16", 90, { composeProject: "monitoring" }),
      mockNetwork("proxy", "bridge", "10.10.0.0/24", 100, { attachable: true, labels: { team: "platform" } }),
      mockNetwork("backup-net", "bridge", "172.22.0.0/16", 60),
      mockNetwork("legacy-net", "bridge", "10.99.0.0/24", 200, { internal: true }),
      mockNetwork("ci-runner_default", "bridge", "172.23.0.0/16", 45, { composeProject: "ci-runner" }),
    );
    const attach: [string, string[]][] = [
      ["shop-api-api-1", ["shop-api_default"]],
      ["shop-api-worker-1", ["shop-api_default"]],
      ["shop-api-redis-1", ["shop-api_default"]],
      ["shop-api-nginx-1", ["shop-api_default", "proxy"]],
      ["monitoring-prometheus-1", ["monitoring_default"]],
      ["monitoring-grafana-1", ["monitoring_default", "proxy"]],
      ["backup-nightly", ["backup-net"]],
    ];
    for (const [ct, nets] of attach) {
      const target = hosts[id].containers.find((x) => x.name === ct);
      if (target && target.networks.length === 0) for (const n of nets) joinNetwork(id, target, byName(n));
    }
  } else {
    for (const ct of hosts[id]?.containers ?? []) if (ct.networks.length === 0) joinNetwork(id, ct, byName("bridge"));
  }
  return store;
}

/** The container list as the daemon shows it: addresses only while up. */
function visibleContainers(id: string): ContainerSummary[] {
  networkStoreOf(id);
  return hosts[id].containers.map((ct) => ({
    ...ct,
    networks: ct.networks.map((l) => ({ ...l, ip: ACTIVE.has(ct.state) ? l.ip : null })),
  }));
}

function findNetwork(id: string, ref: string): MockNetwork {
  if (!isValidNetworkName(ref)) throw fail("docker", `invalid network name "${ref}"`);
  const store = networkStoreOf(id);
  const found =
    store.find((n) => n.network.name === ref || n.network.id === ref) ??
    store.find((n) => n.network.id.startsWith(ref));
  if (!found) throw fail("dockerNotFound", `network ${ref} not found`);
  return found;
}

function networkUsersOf(id: string, n: MockNetwork): ContainerSummary[] {
  return hosts[id].containers.filter((ct) => ct.networks.some((l) => l.networkId === n.network.id));
}

function networkDetailOf(id: string, n: MockNetwork): NetworkDetail {
  const prefix = n.network.pools[0]?.subnet?.split("/")[1] ?? "16";
  const endpoints = networkUsersOf(id, n)
    .filter((ct) => ACTIVE.has(ct.state))
    .map((ct) => {
      const ip = ct.networks.find((l) => l.networkId === n.network.id)?.ip ?? null;
      return {
        containerId: ct.id,
        name: ct.name,
        ipv4: ip ? `${ip}/${prefix}` : null,
        ipv6: null,
        mac: ip ? `02:42:${ip.split(".").map((o) => Number(o).toString(16).padStart(2, "0")).join(":")}` : null,
      };
    })
    .sort((a, b) => a.name.localeCompare(b.name));
  const detail = { ...n.network, labels: { ...n.network.labels }, ipamDriver: "default", options: { ...n.options }, endpoints };
  return {
    ...detail,
    raw: JSON.stringify(
      {
        Name: n.network.name,
        Id: n.network.id,
        Created: new Date(n.network.created * 1000).toISOString(),
        Scope: n.network.scope,
        Driver: n.network.driver,
        EnableIPv6: n.network.ipv6,
        IPAM: { Driver: "default", Config: n.network.pools.map((p) => ({ Subnet: p.subnet, Gateway: p.gateway, IPRange: p.ipRange ?? undefined })) },
        Internal: n.network.internal,
        Attachable: n.network.attachable,
        Options: n.options,
        Labels: n.network.labels,
        Note: "sample data",
      },
      null,
      2,
    ),
  };
}

/** Same checks as `clean_network_spec` in src-tauri, then the daemon's. */
function createNetwork(id: string, spec: NetworkCreate): NetworkDetail {
  const name = spec.name.trim();
  if (!isValidNetworkName(name)) throw fail("invalid", `invalid network name "${name}"`, { field: "name" });
  const t = (s: string | null) => (s?.trim() ? s.trim() : null);
  const subnet = t(spec.subnet);
  const gateway = t(spec.gateway);
  const ipRange = t(spec.ipRange);
  const block = subnet ? parseCidr(subnet) : null;
  if (subnet && (!block || !isBlockStart(block))) throw fail("invalid", `invalid subnet ${subnet}`, { field: "subnet" });
  if (block?.ip.v6 && !spec.ipv6) throw fail("invalid", "an IPv6 subnet needs IPv6 turned on", { field: "subnet" });
  if (!block && (gateway || ipRange))
    throw fail("invalid", "set a subnet first", { field: gateway ? "gateway" : "ipRange" });
  if (block && gateway) {
    const g = parseIp(gateway);
    if (!g || !cidrContains(block, g)) throw fail("invalid", `${gateway} is not inside ${subnet}`, { field: "gateway" });
  }
  if (block && ipRange) {
    const r = parseCidr(ipRange);
    if (!r || r.prefix < block.prefix || !cidrContains(block, r.ip))
      throw fail("invalid", `${ipRange} is not a block inside the subnet`, { field: "ipRange" });
  }
  const store = networkStoreOf(id);
  if (store.some((n) => n.network.name === name)) throw fail("dockerConflict", `network with name ${name} already exists`);
  const driver = t(spec.driver) ?? "bridge";
  if (driver === "overlay") throw fail("docker", "This node is not a swarm manager.");
  if (!["bridge", "macvlan", "ipvlan"].includes(driver)) throw fail("dockerNotFound", `plugin "${driver}" not found`);
  const taken = store.flatMap((n) => n.network.pools.map((p) => (p.subnet ? parseCidr(p.subnet) : null))).filter((c) => c != null);
  const overlaps = (c: NonNullable<ReturnType<typeof parseCidr>>) =>
    taken.some((x) => cidrContains({ ip: x.ip, prefix: Math.min(x.prefix, c.prefix) }, c.ip));
  let pool = subnet;
  if (block && overlaps(block)) throw fail("dockerForbidden", "Pool overlaps with other one on this address space");
  for (let x = 24; !pool && x < 32; x++) {
    const cand = `172.${x}.0.0/16`;
    if (!overlaps(parseCidr(cand)!)) pool = cand;
  }
  const n = mockNetwork(name, driver, pool, 0, {
    internal: spec.internal,
    attachable: spec.attachable,
    ipv6: spec.ipv6,
    labels: { ...spec.labels },
    id: fakeHex(`net-${name}-${Date.now()}`),
  });
  n.network.created = now();
  if (gateway) n.network.pools[0].gateway = gateway;
  if (ipRange) n.network.pools[0].ipRange = ipRange;
  Object.assign(n.options, spec.options);
  store.push(n);
  return networkDetailOf(id, n);
}

function removeNetwork(id: string, ref: string) {
  const n = findNetwork(id, ref);
  if (["bridge", "host", "none"].includes(n.network.name))
    throw fail("dockerForbidden", `${n.network.name} is a pre-defined network and cannot be removed`);
  if (networkUsersOf(id, n).some((ct) => ACTIVE.has(ct.state)))
    throw fail("dockerForbidden", `error while removing network: network ${n.network.name} id ${n.network.id} has active endpoints`);
  networkStore[id] = networkStoreOf(id).filter((x) => x !== n);
}

function connectNetwork(id: string, ref: string, spec: NetworkConnect) {
  const ctRef = spec.container.trim();
  if (!ctRef) throw fail("invalid", "pick a container", { field: "container" });
  const aliases = spec.aliases.map((a) => a.trim()).filter(Boolean);
  if (aliases.some((a) => !isValidAlias(a))) throw fail("invalid", "invalid alias", { field: "aliases" });
  const ip = spec.ipv4?.trim() || null;
  const parsed = ip ? parseIp(ip) : null;
  if (ip && (!parsed || parsed.v6)) throw fail("invalid", `invalid IPv4 address "${ip}"`, { field: "ipv4" });
  const n = findNetwork(id, ref);
  const ct = hosts[id].containers.find((x) => x.name === ctRef || x.id.startsWith(ctRef));
  if (!ct) throw fail("dockerNotFound", `No such container: ${ctRef}`);
  if (n.network.driver === "host" || n.network.driver === "null")
    throw fail("docker", `container cannot be disconnected from host network or connected to ${n.network.name} network`);
  if (ct.networks.some((l) => l.networkId === n.network.id))
    throw fail("dockerForbidden", `endpoint with name ${ct.name} already exists in network ${n.network.name}`);
  if (ip && parsed) {
    const block = n.network.pools[0]?.subnet ? parseCidr(n.network.pools[0].subnet) : null;
    if (!block || n.network.builtin)
      throw fail("docker", "user specified IP address is supported only when connecting to networks with user configured subnets");
    if (!cidrContains(block, parsed)) throw fail("docker", `no configured subnet contains IP address ${ip}`);
    const used = networkUsersOf(id, n).flatMap((x) => x.networks.filter((l) => l.networkId === n.network.id).map((l) => l.ip));
    if (used.includes(ip) || n.network.pools[0].gateway === ip) throw fail("dockerForbidden", `Address already in use: ${ip}`);
  }
  joinNetwork(id, ct, n, ip ?? undefined);
}

function disconnectNetwork(id: string, ref: string, ctRef: string) {
  const n = findNetwork(id, ref);
  const ct = hosts[id].containers.find((x) => x.name === ctRef || x.id.startsWith(ctRef));
  if (!ct) throw fail("dockerNotFound", `No such container: ${ctRef}`);
  if (!ct.networks.some((l) => l.networkId === n.network.id))
    throw fail("dockerForbidden", `container ${ct.id} is not connected to network ${n.network.name}`);
  ct.networks = ct.networks.filter((l) => l.networkId !== n.network.id);
}

/** Like the daemon: every user-made network no running container holds. */
function pruneNetworks(id: string): NetworksRemoved {
  const active = new Set(
    hosts[id].containers.filter((ct) => ACTIVE.has(ct.state)).flatMap((ct) => ct.networks.map((l) => l.networkId)),
  );
  const deleted: string[] = [];
  networkStore[id] = networkStoreOf(id).filter((n) => {
    const gone = !n.network.builtin && !active.has(n.network.id);
    if (gone) deleted.push(n.network.name);
    return !gone;
  });
  return { deleted };
}

/** How the containers made here were asked for, by id. */
const runSpecs = new Map<string, ContainerRun>();

async function runContainer(id: string, spec: ContainerRun): Promise<RunResult> {
  const host = hosts[id];
  const known = () => storeOf(id).find((i) => i.id === spec.image || i.tags.includes(withDefaultTag(spec.image)));
  if (!spec.image.startsWith("sha256:") && (spec.pull || !known())) await pullImage(id, spec.image);
  const hex = fakeHex(`run-${Date.now()}`);
  const name = spec.name ?? `sample_${hex.slice(0, 6)}`;
  if (host.containers.some((x) => x.name === name))
    throw fail("dockerConflict", `Conflict. The container name "/${name}" is already in use`);
  const net = findNetwork(id, spec.network ?? "bridge");
  const ports = (net.network.driver === "host" ? [] : spec.ports).map((p, i) => ({
    ip: p.hostIp ?? "0.0.0.0",
    privatePort: p.containerPort,
    publicPort: p.hostPort ?? 32768 + i,
    protocol: p.protocol as string,
  }));
  for (const p of ports) {
    const taken = host.containers.some(
      (x) => ACTIVE.has(x.state) && x.ports.some((o) => o.publicPort === p.publicPort && o.protocol === p.protocol),
    );
    if (taken) throw fail("docker", `Bind for ${p.ip}:${p.publicPort} failed: port is already allocated`);
  }
  const vols = spec.mounts.filter((m) => m.kind === "volume");
  for (const m of vols) createVolume(id, { name: m.source, driver: null, labels: {}, driverOpts: {} });
  const ct = c(name, spec.image, "running", "Up 1 second", 0, [], null, [0.5, 32, (spec.memory ?? GB) / MB]);
  ct.id = hex;
  ct.imageId = known()!.id;
  ct.ports = ports;
  ct.volumes = vols.map((m) => ({ name: m.source, destination: m.target, readOnly: m.readOnly }));
  joinNetwork(id, ct, net);
  host.containers.push(ct);
  runSpecs.set(ct.id, spec);
  host.info.containersTotal = host.containers.length;
  host.info.containersRunning = host.containers.filter((x) => x.state === "running").length;
  for (const action of ["create", "start"])
    recordMockEvent(id, "container", action, name, { actorId: ct.id, attributes: { image: spec.image } });
  return { id: ct.id, name, warnings: [] };
}

function volumeUsageOf(id: string): VolumeUsage[] {
  return volumeStoreOf(id).map((v) => ({
    name: v.volume.name,
    size: v.size,
    refCount: volumeUsers(id, v.volume.name).length,
  }));
}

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
      configFiles: cs.find((x) => x.compose?.configFiles.length)?.compose?.configFiles ?? [],
      running: cs.filter((x) => x.state === "running").length,
      containers: cs,
    };
  };
  const groups = [...projects.keys()].sort().map((p) => make(p, projects.get(p)!));
  if (standalone.length) groups.push(make(null, standalone));
  return groups;
}

const fail = (code: string, message: string, extra?: Partial<CommandError>): CommandError => ({
  code,
  message,
  ...extra,
});

function slug(name: string): string {
  const base =
    name
      .toLowerCase()
      .replace(/đ/g, "d")
      .normalize("NFD")
      .replace(/\p{M}/gu, "")
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "") || "server";
  let id = base;
  for (let n = 2; profiles.some((p) => p.id === id); n++) id = `${base}-${n}`;
  return id;
}

function toProfile(input: ServerInput, id: string): ServerProfile {
  const req = (v: string, field: string) => {
    if (!v.trim()) throw fail("invalid", `${field} is required`, { field });
    return v.trim();
  };
  const auth = input.auth;
  if (auth.kind === "keyFile") req(auth.path, "keyPath");
  if (input.port < 1 || input.port > 65535) throw fail("invalid", "port must be 1–65535", { field: "port" });
  return {
    id,
    name: req(input.name, "name"),
    group: input.group.trim() || "Servers",
    host: req(input.host, "host"),
    port: input.port,
    user: req(input.user, "user"),
    auth,
    proxyJump: input.proxyJump?.trim() || null,
    transport: input.transport,
    dockerSocket: input.dockerSocket.trim() || "/var/run/docker.sock",
    production: input.production,
    allowSudo: input.allowSudo,
  };
}

/** Fake probe: hosts ending in ".invalid" are unreachable, user "bad" fails login. */
function probe(input: ServerInput): ProbeReport {
  const p = toProfile(input, input.id ?? "");
  const addr = `${p.host}:${p.port}`;
  const skipped = (id: ProbeReport["steps"][number]["id"]) => ({ id, status: "skipped" as const, detail: "", ms: null });
  if (p.host.endsWith(".invalid")) {
    return {
      ok: false,
      hostKey: null,
      hostKeyStatus: null,
      steps: [
        { id: "tcp", status: "failed", detail: `${addr}: Connection refused (os error 61)`, ms: null },
        skipped("hostKey"), skipped("auth"), skipped("docker"), skipped("dockerVersion"), skipped("compose"),
      ],
    };
  }
  const trusted = input.trustedHostKey ?? (input.id ? knownHosts[input.id] : undefined);
  const hostKeyStatus = !trusted ? "new" : trusted === MOCK_HOST_KEY ? "trusted" : "changed";
  const keyStep = {
    id: "hostKey" as const,
    status: hostKeyStatus === "trusted" ? ("ok" as const) : hostKeyStatus === "new" ? ("warn" as const) : ("failed" as const),
    detail: `ssh-ed25519 ${MOCK_HOST_KEY}`,
    ms: null,
  };
  const hostKey = { algorithm: "ssh-ed25519", fingerprint: MOCK_HOST_KEY };
  const stop = hostKeyStatus === "changed" || (hostKeyStatus === "new" && p.auth.kind === "password");
  if (stop) {
    return {
      ok: false, hostKey, hostKeyStatus,
      steps: [{ id: "tcp", status: "ok", detail: addr, ms: 18 }, keyStep, skipped("auth"), skipped("docker"), skipped("dockerVersion"), skipped("compose")],
    };
  }
  if (p.user === "bad") {
    return {
      ok: false, hostKey, hostKeyStatus,
      steps: [
        { id: "tcp", status: "ok", detail: addr, ms: 18 }, keyStep,
        { id: "auth", status: "failed", detail: `authentication failed for bad: key rejected`, ms: null },
        skipped("docker"), skipped("dockerVersion"), skipped("compose"),
      ],
    };
  }
  return {
    ok: true, hostKey, hostKeyStatus,
    steps: [
      { id: "tcp", status: "ok", detail: addr, ms: 18 },
      keyStep,
      { id: "auth", status: "ok", detail: `${p.user}@${p.host}`, ms: 142 },
      { id: "docker", status: "ok", detail: `socket forward ${p.dockerSocket}`, ms: null },
      { id: "dockerVersion", status: "ok", detail: "Docker 27.3.1 · API 1.47 · Ubuntu 24.04", ms: null },
      { id: "compose", status: "ok", detail: "2.29.7", ms: null },
    ],
  };
}

const agentKeys: AgentKey[] = [
  { algorithm: "ssh-ed25519", fingerprint: "SHA256:q8ZkVt3Lw9Yb2Nc5Xr7Hp1Jm4Gd6Sf0Ae8Ku3Ox2Fv", comment: "me@laptop" },
  { algorithm: "rsa-sha2-512", fingerprint: "SHA256:Lm3PzQ7wE1rT5yU9iO2pA6sD4fG8hJ0kL3zX7cV9aQe", comment: "deploy-ci" },
];

const sshConfigHosts: SshConfigHost[] = [
  { alias: "prod-api", hostName: "10.0.1.12", user: "deploy", port: 22, identityFile: "~/.ssh/prod_ed25519", proxyJump: null },
  { alias: "staging", hostName: "staging.example.com", user: "deploy", port: null, identityFile: null, proxyJump: "bastion@jump.example.com:22" },
];


// ---- Compose (same sample files and rules as the Rust mock) ----

const SHOP_API_COMPOSE = `services:
  api:
    image: ghcr.io/nem/shop-api:1.8.2
    env_file: .env
    ports: ["8080:80"]
    volumes:
      - uploads:/app/uploads
    depends_on: [redis]
  worker:
    image: ghcr.io/nem/shop-api:1.8.2
    command: ["worker"]
    env_file: .env
    volumes:
      - uploads:/app/uploads:ro
  redis:
    image: redis:7.4-alpine
    volumes:
      - redis-data:/data
  nginx:
    image: nginx:1.27
    ports: ["80:80", "443:443"]
    networks: [default, proxy]

volumes:
  uploads: {}
  redis-data: {}

networks:
  proxy:
    external: true
`;

const SHOP_API_ENV = "# Read by api and worker\nAPP_ENV=production\nREDIS_URL=redis://redis:6379/0\nLOG_LEVEL=info\n";

const MONITORING_COMPOSE = `services:
  prometheus:
    image: prom/prometheus:v2.54
    ports: ["9090:9090"]
    volumes:
      - prometheus-data:/prometheus
  grafana:
    image: grafana/grafana:11.2
    ports: ["3000:3000"]
    volumes:
      - grafana-data:/var/lib/grafana
    networks: [default, proxy]

volumes:
  prometheus-data: {}
  grafana-data: {}

networks:
  proxy:
    external: true
`;

const composeFiles: Record<string, Map<string, string>> = {
  "prod-api-01": new Map([
    ["/srv/shop-api/docker-compose.yml", SHOP_API_COMPOSE],
    ["/srv/shop-api/.env", SHOP_API_ENV],
    ["/opt/monitoring/compose.yml", MONITORING_COMPOSE],
  ]),
};
/** Containers a `down` took away, by host and project; `up` brings them back. */
const composeDown: Record<string, Map<string, ContainerSummary[]>> = {};

const filesOf = (id: string) => (composeFiles[id] ??= new Map());

function contentVersion(text: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 0x01000193) >>> 0;
  return `${text.length.toString(16)}-${h.toString(16).padStart(8, "0")}`;
}

const envPath = (p: ComposeProject) => `${p.workingDir.replace(/\/+$/, "")}/.env`;
const kindOf = (p: ComposeProject, path: string): ComposeFileKind => (path === envPath(p) ? "env" : "config");

function checkTarget(p: ComposeProject, path?: string) {
  if (!/^[a-z0-9][a-z0-9_-]*$/.test(p.name)) throw fail("composeNotEditable", "not a file of this project: invalid project");
  if (path !== undefined && path !== envPath(p) && !p.configFiles.includes(path))
    throw fail("composeNotEditable", `not a file of this project: ${path}`);
}

function composeProblem(content: string, kind: ComposeFileKind): string | null {
  const lines = content.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const body = line.trim();
    if (!body || body.startsWith("#")) continue;
    if (kind === "env") {
      const key = body.split("=")[0];
      if (!body.includes("=") || !/^[A-Za-z_][A-Za-z0-9_]*$/.test(key))
        return `failed to read .env: line ${i + 1}: unexpected character in variable name ${JSON.stringify(body)}`;
    } else {
      if (/^ *\t/.test(line)) return `yaml: line ${i + 1}: found character that cannot start any token`;
      if (!body.startsWith("-") && !body.includes(":")) return `yaml: line ${i + 1}: could not find expected ':'`;
    }
  }
  if (kind === "config" && !lines.some((l) => l.startsWith("services:")))
    return "no service is defined: the file has no top-level `services:`";
  return null;
}

function fileOf(id: string, p: ComposeProject, path: string): ComposeFile {
  const content = filesOf(id).get(path);
  return {
    path,
    kind: kindOf(p, path),
    exists: content !== undefined,
    content: content ?? "",
    version: contentVersion(content ?? ""),
  };
}

function composeFileList(id: string, p: ComposeProject): ComposeFile[] {
  checkTarget(p);
  const files = p.configFiles.map((path) => {
    const f = fileOf(id, p, path);
    if (!f.exists) throw fail("composeFailed", `${path}: no such file`);
    return f;
  });
  if (!files.length) throw fail("composeFailed", `no Compose file in ${p.workingDir}`);
  return [...files, fileOf(id, p, envPath(p))];
}

function composeCheck(p: ComposeProject, path: string, content: string): ComposeCheck {
  checkTarget(p, path);
  const problem = composeProblem(content, kindOf(p, path));
  return { ok: problem == null, output: problem ?? "" };
}

function stamp(d: Date): string {
  const two = (n: number) => String(n).padStart(2, "0");
  return `${d.getUTCFullYear()}${two(d.getUTCMonth() + 1)}${two(d.getUTCDate())}-${two(d.getUTCHours())}${two(d.getUTCMinutes())}${two(d.getUTCSeconds())}`;
}

function composeSave(id: string, p: ComposeProject, save: ComposeSave): ComposeSaved {
  checkTarget(p, save.path);
  if (fileOf(id, p, save.path).version !== save.baseVersion)
    throw fail("composeChanged", `${save.path} changed on the server since it was opened`);
  const problem = composeProblem(save.content, kindOf(p, save.path));
  if (problem) throw fail("composeInvalid", problem);
  const files = filesOf(id);
  const old = files.get(save.path);
  let backup: string | null = null;
  if (old !== undefined) {
    const cut = save.path.lastIndexOf("/");
    backup = `${save.path.slice(0, cut)}/.nem-backup/${save.path.slice(cut + 1)}.${stamp(new Date())}`;
    files.set(backup, old);
  }
  files.set(save.path, save.content);
  return { file: fileOf(id, p, save.path), backup };
}

const ACTION_ARGS: Record<ComposeAction, string> = {
  up: "up -d",
  pull: "pull",
  restart: "restart",
  stop: "stop",
  down: "down",
};

async function composeRun(id: string, p: ComposeProject, action: ComposeAction): Promise<ComposeRun> {
  checkTarget(p);
  const started = Date.now();
  // Pulls and starts take a moment on a real host.
  await new Promise((r) => setTimeout(r, action === "pull" ? 1500 : 700));
  const host = hosts[id];
  const ours = (ct: ContainerSummary) => ct.compose?.project === p.name;
  const lines: string[] = [];
  const down = (composeDown[id] ??= new Map());
  if (action === "up" && down.has(p.name)) {
    for (const ct of down.get(p.name)!) {
      ct.state = "created";
      lines.push(` Container ${ct.name}  Created`);
      host.containers.push(ct);
    }
    down.delete(p.name);
  }
  if (action === "down") {
    const gone = host.containers.filter(ours);
    host.containers = host.containers.filter((ct) => !ours(ct));
    for (const ct of gone) lines.push(` Container ${ct.name}  Stopped`, ` Container ${ct.name}  Removed`);
    if (gone.length) down.set(p.name, gone);
  }
  for (const ct of host.containers.filter(ours).sort((a, b) => a.name.localeCompare(b.name))) {
    if (action === "pull") lines.push(` ${ct.compose?.service ?? ct.name} Pulled`);
    if (action === "up" && ct.state === "running") lines.push(` Container ${ct.name}  Running`);
    else if (action === "up" || action === "restart") {
      ct.state = "running";
      ct.status = "Up 1 second";
      ct.exitCode = null;
      ct.stats ??= { cpuPercent: 0.5, memUsedBytes: 32 * MB, memLimitBytes: 1024 * MB };
      lines.push(` Container ${ct.name}  Started`);
    } else if (action === "stop") {
      ct.state = "exited";
      ct.status = "Exited (0) 1 second ago";
      ct.exitCode = 0;
      ct.stats = null;
      lines.push(` Container ${ct.name}  Stopped`);
    }
  }
  host.info.containersTotal = host.containers.length;
  host.info.containersRunning = host.containers.filter((x) => x.state === "running").length;
  if (!lines.length) lines.push(`no container found for project "${p.name}"`);
  return {
    action,
    command: `docker compose ${ACTION_ARGS[action]}`,
    ok: true,
    exitCode: 0,
    output: lines.join("\n") + "\n",
    truncated: false,
    durationMs: Date.now() - started,
    finishedAt: Math.floor(Date.now() / 1000),
  };
}

export async function mockInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  await new Promise((r) => setTimeout(r, 120)); // feel a little like a network
  const id = args?.serverId as string | undefined;
  const p = profiles.find((x) => x.id === id);

  switch (cmd) {
    case "list_servers":
      return profiles.map<ServerListItem>((pr) => ({
        builtin: builtinIds.has(pr.id),
        profile: pr,
        connection: connections[pr.id] ?? { state: "disconnected" },
        containerCount:
          connections[pr.id]?.state === "connected" ? (hosts[pr.id]?.info.containersTotal ?? null) : null,
      })) as T;
    case "server_overview":
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      if (hosts[p.id]) hosts[p.id].info.images = storeOf(p.id).length;
      return {
        profile: p,
        address: `${p.user}@${p.host}:${p.port}`,
        connection: connections[p.id] ?? { state: "disconnected" },
        info: connections[p.id]?.state === "connected" && hosts[p.id] ? { ...hosts[p.id].info } : null,
        builtin: builtinIds.has(p.id),
        hostKeyVerified:
          connections[p.id]?.state === "connected" && !builtinIds.has(p.id) ? true : null,
      } as T;
    case "list_container_groups":
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      if (!hosts[p.id] || connections[p.id]?.state !== "connected")
        throw fail("notConnected", `server ${id} is not connected`);
      return groupByCompose(visibleContainers(p.id)) as T;
    case "list_images":
    case "disk_usage":
    case "recent_events":
    case "list_events":
    case "event_store_status":
    case "install_event_store":
    case "remove_event_store":
    case "host_stats": {
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      if (!hosts[p.id] || connections[p.id]?.state !== "connected")
        throw fail("notConnected", `server ${id} is not connected`);
      if (cmd === "list_images") return imagesOf(p.id) as T;
      if (cmd === "disk_usage") {
        await new Promise((r) => setTimeout(r, 600)); // /system/df is slow
        return diskOf(p.id) as T;
      }
      if (cmd === "recent_events") {
        return eventsOf(p.id)
          .filter(
            (e) =>
              (e.kind === "container" || e.kind === "image") &&
              (OVERVIEW_EVENTS.has(e.action) || e.action.startsWith("health_status")),
          )
          .slice(0, 12) as T;
      }
      if (cmd === "list_events") {
        return listMockEvents(p.id, (args?.query as EventsQuery | undefined) ?? {}) as T;
      }
      if (cmd === "event_store_status") return recorderStatus(p.id) as T;
      if (cmd === "install_event_store") {
        await new Promise((r) => setTimeout(r, 1200)); // pulls an image
        recorders[p.id] = true;
        return recorderStatus(p.id) as T;
      }
      if (cmd === "remove_event_store") {
        if (args!.deleteEvents) delete recorders[p.id];
        else if (p.id in recorders) recorders[p.id] = false;
        return undefined as T;
      }
      return hostStats(p.id) as T;
    }
    case "list_port_forwards":
      return forwards.map(forwardView) as T;
    case "save_port_forward": {
      const input = args as unknown as Omit<PortForward, "id"> & { id: number | null };
      if (input.target.kind === "host" && !/^[\w.:-]+$/.test(input.target.host))
        throw fail("invalid", "not a valid target", { field: "host" });
      const old = forwards.find((f) => f.id === input.id);
      const next = {
        ...input,
        id: old?.id ?? Math.max(0, ...forwards.map((f) => f.id)) + 1,
        enabled: old?.enabled ?? true,
      };
      forwards = old ? forwards.map((f) => (f === old ? next : f)) : [...forwards, next];
      return undefined as T;
    }
    case "enable_port_forward":
      forwards = forwards.map((f) => (f.id === args!.id ? { ...f, enabled: args!.enabled as boolean } : f));
      return undefined as T;
    case "delete_port_forward":
      forwards = forwards.filter((f) => f.id !== args!.id);
      return undefined as T;
    case "list_registry_logins":
    case "registry_login":
    case "registry_logout":
    case "inspect_image":
    case "pull_image":
    case "remove_image":
    case "prune_images": {
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      if (!hosts[p.id] || connections[p.id]?.state !== "connected")
        throw fail("notConnected", `server ${id} is not connected`);
      if (cmd === "list_registry_logins") return [...(registryLogins[p.id] ?? [])] as T;
      if (cmd === "registry_login") return (await registryLogin(p.id, args!)) as T;
      if (cmd === "registry_logout") {
        registryLogins[p.id] = (registryLogins[p.id] ?? []).filter((l) => l.registry !== args!.registry);
        return undefined as T;
      }
      if (cmd === "inspect_image") return imageDetailOf(findImage(p.id, args!.image as string)) as T;
      if (cmd === "pull_image") return (await pullImage(p.id, args!.reference as string)) as T;
      if (cmd === "remove_image")
        return removeImage(p.id, args!.image as string, args!.force as boolean) as T;
      return pruneImages(p.id, args!.all as boolean) as T;
    }
    case "list_volumes":
    case "volume_usage":
    case "inspect_volume":
    case "create_volume":
    case "remove_volume":
    case "prune_volumes": {
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      if (!hosts[p.id] || connections[p.id]?.state !== "connected")
        throw fail("notConnected", `server ${id} is not connected`);
      switch (cmd) {
        case "list_volumes":
          return volumeStoreOf(p.id)
            .map((v) => ({ ...v.volume, labels: { ...v.volume.labels } }))
            .sort((a, b) => a.name.localeCompare(b.name)) as T;
        case "volume_usage":
          await new Promise((r) => setTimeout(r, 700)); // the daemon measures every volume
          return volumeUsageOf(p.id) as T;
        case "inspect_volume":
          return volumeDetailOf(findVolume(p.id, args!.name as string)) as T;
        case "create_volume":
          return createVolume(p.id, args!.spec as VolumeCreate) as T;
        case "remove_volume":
          removeVolume(p.id, args!.name as string);
          return undefined as T;
        default:
          return pruneVolumes(p.id, args!.all as boolean) as T;
      }
    }
    case "list_networks":
    case "inspect_network":
    case "create_network":
    case "remove_network":
    case "connect_network":
    case "disconnect_network":
    case "prune_networks": {
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      if (!hosts[p.id] || connections[p.id]?.state !== "connected")
        throw fail("notConnected", `server ${id} is not connected`);
      const ref = args?.network as string;
      switch (cmd) {
        case "list_networks":
          return networkStoreOf(p.id)
            .map((n) => ({ ...n.network, labels: { ...n.network.labels }, pools: n.network.pools.map((x) => ({ ...x })) }))
            .sort((a, b) => a.name.localeCompare(b.name)) as T;
        case "inspect_network":
          return networkDetailOf(p.id, findNetwork(p.id, ref)) as T;
        case "create_network":
          return createNetwork(p.id, args!.spec as NetworkCreate) as T;
        case "remove_network":
          removeNetwork(p.id, ref);
          return undefined as T;
        case "connect_network":
          connectNetwork(p.id, ref, args!.spec as NetworkConnect);
          return undefined as T;
        case "disconnect_network":
          disconnectNetwork(p.id, ref, args!.container as string);
          return undefined as T;
        default:
          return pruneNetworks(p.id) as T;
      }
    }
    case "run_container":
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      if (!hosts[p.id] || connections[p.id]?.state !== "connected")
        throw fail("notConnected", `server ${id} is not connected`);
      return (await runContainer(p.id, args!.spec as ContainerRun)) as T;
    case "list_compose_files":
    case "check_compose_file":
    case "save_compose_file":
    case "run_compose": {
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      if (!hosts[p.id] || connections[p.id]?.state !== "connected")
        throw fail("notConnected", `server ${id} is not connected`);
      const project = args!.project as ComposeProject;
      switch (cmd) {
        case "list_compose_files":
          return composeFileList(p.id, project) as T;
        case "check_compose_file":
          return composeCheck(project, args!.path as string, args!.content as string) as T;
        case "save_compose_file":
          return composeSave(p.id, project, args!.save as ComposeSave) as T;
        default:
          return (await composeRun(p.id, project, args!.action as ComposeAction)) as T;
      }
    }
    case "container_action":
    case "remove_container":
    case "inspect_container":
    case "container_logs":
    case "container_stats":
    case "list_container_files":
    case "read_container_file": {
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      const host = hosts[p.id];
      if (!host || connections[p.id]?.state !== "connected")
        throw fail("notConnected", `server ${id} is not connected`);
      const ref = args!.containerId as string;
      const target = host.containers.find((x) => x.name === ref || x.id.startsWith(ref));
      if (!target) throw fail("dockerNotFound", `No such container: ${ref}`);
      if (cmd === "container_action") {
        const action = args!.action as ContainerAction;
        const nets = networkStoreOf(p.id);
        const gone = target.networks.find((l) => !nets.some((n) => n.network.id === l.networkId));
        if ((action === "start" || action === "restart") && gone)
          throw fail("dockerNotFound", `network ${gone.name} not found`);
        actOn(target, action);
        host.info.containersRunning = host.containers.filter((x) => x.state === "running").length;
        recordMockEvent(p.id, "container", action, target.name, {
          actorId: target.id,
          exitCode: target.exitCode,
          attributes: {
            image: target.image,
            ...(target.compose
              ? {
                  "com.docker.compose.project": target.compose.project,
                  ...(target.compose.service ? { "com.docker.compose.service": target.compose.service } : {}),
                }
              : {}),
          },
        });
        return undefined as T;
      }
      if (cmd === "remove_container") {
        if (target.state === "running" && !args!.force)
          throw fail("dockerConflict", `cannot remove container ${target.name}: container is running`);
        host.containers.splice(host.containers.indexOf(target), 1);
        if (args!.volumes) {
          // Its anonymous volumes go with it; named ones stay.
          const mine = new Set(target.volumes.map((m) => m.name));
          volumeStore[p.id] = volumeStoreOf(p.id).filter(
            (v) => !(v.volume.anonymous && mine.has(v.volume.name) && volumeUsers(p.id, v.volume.name).length === 0),
          );
        }
        host.info.containersTotal = host.containers.length;
        host.info.containersRunning = host.containers.filter((x) => x.state === "running").length;
        recordMockEvent(p.id, "container", "destroy", target.name, {
          actorId: target.id,
          attributes: { image: target.image },
        });
        return undefined as T;
      }
      if (cmd === "list_container_files")
        return mockList(target.id, args!.path as string, target.state !== "running") as T;
      if (cmd === "read_container_file") return mockRead(target.id, args!.path as string) as T;
      if (cmd === "inspect_container") return inspectOf(target, networkStoreOf(p.id)) as T;
      if (cmd === "container_logs") return logsOf(target, args!.query as LogsQuery) as T;
      return statsOf(target) as T;
    }
    case "connect_server":
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      if (!builtinIds.has(p.id)) {
        if (!knownHosts[p.id]) {
          const message = `unknown host key for ${p.host} (${MOCK_HOST_KEY}): confirm it first`;
          connections[p.id] = { state: "failed", message };
          throw fail("hostKeyUnknown", message, { hostKey: MOCK_HOST_KEY });
        }
        // Saved servers "connect" to an empty sample host.
        hosts[p.id] ??= {
          info: { dockerVersion: "27.3.1", apiVersion: "1.47", os: "Ubuntu 24.04", composeVersion: "2.29.7", containersTotal: 1, containersRunning: 1, images: 1, ncpu: 2, memTotal: 4 * GB, dockerRootDir: "/var/lib/docker" },
          containers: smallHost(p.id),
        };
      }
      if (!hosts[p.id]) {
        const message = `${p.name} is a sample server with no real host`;
        connections[p.id] = { state: "failed", message };
        throw fail("sshUnreachable", message);
      }
      connections[p.id] = { state: "connected", latencyMs: 20, transport: "socketForward" };
      return mockInvoke<T>("server_overview", args);
    case "disconnect_server":
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      connections[p.id] = { state: "disconnected" };
      return undefined as T;
    case "test_connection":
      return probe(args!.input as ServerInput) as T;
    case "save_server": {
      const input = args!.input as ServerInput;
      if (input.id && builtinIds.has(input.id)) throw fail("readOnly", `${input.id} is built in`);
      const existing = input.id ? profiles.findIndex((x) => x.id === input.id) : -1;
      if (input.id && existing < 0) throw fail("serverNotFound", `server ${input.id} not found`);
      const saved = toProfile(input, input.id ?? slug(input.name));
      const hasExistingSecret = existing >= 0 && savedSecrets.has(saved.id);
      if (saved.auth.kind === "password" && !input.secret && (!hasExistingSecret || input.clearSecret))
        throw fail("invalid", "password is required", { field: "secret" });
      if (existing >= 0) profiles[existing] = saved;
      else profiles.push(saved);
      if (input.trustedHostKey) knownHosts[saved.id] = input.trustedHostKey;
      if (saved.auth.kind === "agent" || (input.clearSecret && !input.secret)) {
        savedSecrets.delete(saved.id);
      } else if (input.secret) {
        savedSecrets.set(saved.id, input.saveSecret ? "keychain" : "session");
      } else if (existing >= 0 && savedSecrets.has(saved.id)) {
        savedSecrets.set(saved.id, input.saveSecret ? "keychain" : "session");
      }
      return saved as T;
    }
    case "delete_server":
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      if (builtinIds.has(p.id)) throw fail("readOnly", `${p.id} is built in`);
      profiles.splice(profiles.indexOf(p), 1);
      savedSecrets.delete(p.id);
      delete connections[p.id];
      delete knownHosts[p.id];
      return undefined as T;
    case "trust_host_key":
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      knownHosts[p.id] = args!.fingerprint as string;
      return undefined as T;
    case "server_secret_status": {
      if (!id) {
        return {
          password: false,
          passphrase: false,
          savedInKeychain: false,
          keychainAvailable: true,
        } as T;
      }
      if (!p) throw fail("serverNotFound", `server ${id} not found`);
      const where = savedSecrets.get(p.id);
      const has = where != null;
      return {
        password: p.auth.kind === "password" && has,
        passphrase: p.auth.kind === "keyFile" && has,
        savedInKeychain: where === "keychain",
        keychainAvailable: true,
      } as T;
    }
    case "list_agent_keys":
      return agentKeys as T;
    case "import_ssh_config":
      return sshConfigHosts as T;
    default:
      throw fail("unknownCommand", cmd);
  }
}

// ----- one container -----

function actOn(t: ContainerSummary, action: ContainerAction) {
  const conflict = (what: string) => fail("dockerConflict", `Container ${t.name} is ${what}`);
  if ((action === "kill" || action === "pause") && t.state !== "running") throw conflict("not running");
  if (action === "unpause" && t.state !== "paused") throw conflict("not paused");
  if (action === "start" && t.state === "paused") throw conflict("paused, unpause it instead");
  const next: ContainerState =
    action === "pause" ? "paused" : action === "stop" || action === "kill" ? "exited" : "running";
  if (t.state === next) return;
  t.state = next;
  t.exitCode = action === "stop" ? 0 : action === "kill" ? 137 : null;
  t.status =
    next === "paused"
      ? "Up 1 second (Paused)"
      : next === "running"
        ? "Up 1 second"
        : `Exited (${t.exitCode}) 1 second ago`;
  t.stats = next === "running" ? (t.stats ?? { cpuPercent: 0.5, memUsedBytes: 32 * MB, memLimitBytes: 1024 * MB }) : null;
}

function inspectOf(t: ContainerSummary, nets: MockNetwork[]): ContainerDetail {
  const running = t.state === "running";
  const project = t.compose?.project ?? null;
  const labels: Record<string, string> = {};
  if (t.compose) {
    labels["com.docker.compose.project"] = t.compose.project;
    if (t.compose.service) labels["com.docker.compose.service"] = t.compose.service;
    if (t.compose.workingDir) labels["com.docker.compose.project.working_dir"] = t.compose.workingDir;
    if (t.compose.configFiles.length)
      labels["com.docker.compose.project.config_files"] = t.compose.configFiles.join(",");
  }
  const detail: Omit<ContainerDetail, "raw"> = {
    id: t.id,
    name: t.name,
    image: t.image,
    imageId: `sha256:${t.id.split("").reverse().join("")}`,
    state: t.state,
    startedAt: Math.min(t.created + 5, now()),
    finishedAt: running ? null : now() - 3600,
    exitCode: t.exitCode,
    oomKilled: false,
    error: null,
    health: running ? "healthy" : null,
    restartCount: t.state === "restarting" ? 14 : 0,
    restartPolicy: "unless-stopped",
    created: t.created,
    command: "/docker-entrypoint.sh serve",
    workingDir: "/app",
    user: null,
    hostname: t.id.slice(0, 12),
    tty: false,
    env: [
      "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
      "APP_ENV=production",
      "DATABASE_URL=postgres://app:sample-password@db:5432/app",
      "LOG_LEVEL=info",
    ],
    labels,
    ports: t.ports,
    mounts: [
      ...t.volumes.map((m) => ({
        kind: "volume",
        name: m.name,
        source: `/var/lib/docker/volumes/${m.name}/_data`,
        destination: m.destination,
        readOnly: m.readOnly,
      })),
      { kind: "bind", name: null, source: `/srv/${project ?? t.name}/config`, destination: "/app/config", readOnly: true },
    ],
    networks: t.networks.map((l) => {
      const n = nets.find((x) => x.network.id === l.networkId);
      return {
        name: l.name,
        ip: ACTIVE.has(t.state) ? l.ip : null,
        gateway: n?.network.pools[0]?.gateway ?? null,
        mac: null,
        aliases: n?.network.composeProject && t.compose?.service ? [t.compose.service] : [],
      };
    }),
    compose: t.compose,
    memoryLimit: t.stats?.memLimitBytes ?? null,
    cpuLimit: 2,
  };
  const spec = runSpecs.get(t.id);
  if (spec) {
    Object.assign(detail, {
      health: null,
      restartPolicy: spec.restart,
      command: [...spec.entrypoint, ...spec.command].join(" "),
      workingDir: spec.workingDir,
      user: spec.user,
      tty: spec.interactive,
      env: spec.env,
      labels: spec.labels,
      mounts: [
        ...detail.mounts.filter((m) => m.kind === "volume"),
        ...spec.mounts
          .filter((m) => m.kind === "bind")
          .map((m) => ({ kind: "bind", name: null, source: m.source, destination: m.target, readOnly: m.readOnly })),
      ],
      memoryLimit: spec.memory,
      cpuLimit: spec.cpus,
    } satisfies Partial<ContainerDetail>);
  }
  return { ...detail, raw: JSON.stringify({ Id: t.id, Name: `/${t.name}`, Note: "sample data", ...detail }, null, 2) };
}

const LOG_PATHS = [
  "GET /api/v1/products 200 12ms",
  "GET /healthz 200 1ms",
  "POST /api/v1/cart 201 31ms",
  "GET /api/v1/products/8812 200 8ms",
  "GET /api/v1/me 401 2ms",
  "DELETE /api/v1/cart/77 204 11ms",
];

function logLine(t: number): LogLine {
  const n = Math.floor(t / 2);
  const ts = new Date(t * 1000).toISOString().replace(/\.\d+Z$/, ".000000000Z");
  if (n % 23 === 7) return { stream: "stdout", ts, text: "WARN  db pool 18/20 connections in use" };
  if (n % 23 === 15)
    return { stream: "stderr", ts, text: `ERROR payment upstream timeout after 5000ms order_id=${88000 + (n % 1000)}` };
  return { stream: "stdout", ts, text: `INFO  http ${LOG_PATHS[n % LOG_PATHS.length]}` };
}

/** One line every 2 s, the last one "now" (or an hour ago when stopped). */
function logsOf(t: ContainerSummary, q: LogsQuery): LogLine[] {
  let end = t.state === "running" ? now() : now() - 3600;
  end -= end % 2;
  const tail = Math.min(q.tail ?? 10_000, 10_000);
  let start = q.after ? Math.floor(Date.parse(q.after) / 1000) + 1 : end - (tail - 1) * 2;
  if (q.since != null) start = Math.max(start, q.since);
  start += start % 2;
  const out: LogLine[] = [];
  for (let s = start; s <= end; s += 2) out.push(logLine(s));
  return out;
}

function statsOf(t: ContainerSummary): ContainerStats {
  const ms = Date.now();
  const base: ContainerStats = {
    readMs: ms, cpuPercent: null, cpuTotal: 0, systemCpu: 0, onlineCpus: 2,
    memUsed: 0, memLimit: 0, netRx: 0, netTx: 0, blkRead: 0, blkWrite: 0, pids: null,
  };
  if (t.state !== "running" || !t.stats) return base;
  const wobble = 1 + 0.25 * Math.sin(ms / 7000);
  return {
    ...base,
    cpuPercent: t.stats.cpuPercent * wobble,
    memUsed: Math.round(t.stats.memUsedBytes * (0.98 + 0.02 * wobble)),
    memLimit: t.stats.memLimitBytes,
    netRx: ms * 1800,
    netTx: ms * 640,
    blkWrite: ms * 12,
    pids: 12,
  };
}

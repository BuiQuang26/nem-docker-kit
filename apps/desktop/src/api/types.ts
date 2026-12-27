// Mirrors the serde models in crates/nem-core and the payloads of
// src-tauri/src/commands.rs. Keep both sides in sync (to be generated with
// ts-rs/specta later).

export type ServerId = string;

export type AuthMethod =
  | { kind: "agent"; fingerprint: string | null }
  | { kind: "keyFile"; path: string }
  | { kind: "password" };

export type TransportPreference = "auto" | "socketForward" | "dialStdio" | "cli";
export type ActiveTransport = "socketForward" | "dialStdio" | "cli";

export interface ServerProfile {
  id: ServerId;
  name: string;
  group: string;
  host: string;
  port: number;
  user: string;
  auth: AuthMethod;
  proxyJump: string | null;
  transport: TransportPreference;
  dockerSocket: string;
  production: boolean;
  allowSudo: boolean;
}

export type ConnectionState =
  | { state: "disconnected" }
  | { state: "connecting" }
  | { state: "connected"; latencyMs: number; transport: ActiveTransport }
  | { state: "reconnecting"; attempt: number }
  | { state: "failed"; message: string };

export interface ServerInfo {
  dockerVersion: string;
  apiVersion: string;
  os: string;
  composeVersion: string | null;
  containersTotal: number;
  containersRunning: number;
  images: number;
  ncpu: number;
  memTotal: number;
  dockerRootDir: string;
}

export interface ServerListItem {
  profile: ServerProfile;
  connection: ConnectionState;
  containerCount: number | null;
  /** Dev/demo server: cannot be edited or deleted. */
  builtin: boolean;
}

export interface ServerOverview {
  profile: ServerProfile;
  address: string;
  connection: ConnectionState;
  info: ServerInfo | null;
  builtin: boolean;
  /** true: host key matched the saved one; false: accepted unseen (dev host); null: sample data or offline. */
  hostKeyVerified: boolean | null;
}

/** Payload of the Add / Edit server form (src-tauri/src/form.rs). */
export interface ServerInput {
  id: ServerId | null;
  name: string;
  group: string;
  host: string;
  port: number;
  user: string;
  auth: AuthMethod;
  proxyJump: string | null;
  transport: TransportPreference;
  dockerSocket: string;
  production: boolean;
  allowSudo: boolean;
  /** Password or passphrase just typed; null keeps the saved one. */
  secret: string | null;
  saveSecret: boolean;
  /** Explicitly remove any stored secret (e.g. switching to an unencrypted key). */
  clearSecret?: boolean;
  trustedHostKey: string | null;
}

export type StepId = "tcp" | "hostKey" | "auth" | "docker" | "dockerVersion" | "compose";
export type StepStatus = "ok" | "warn" | "failed" | "skipped";
export type HostKeyStatus = "trusted" | "new" | "changed";

export interface ProbeStep {
  id: StepId;
  status: StepStatus;
  detail: string;
  ms: number | null;
}

export interface ProbeReport {
  steps: ProbeStep[];
  hostKey: { algorithm: string; fingerprint: string } | null;
  hostKeyStatus: HostKeyStatus | null;
  ok: boolean;
}

export interface AgentKey {
  algorithm: string;
  fingerprint: string;
  comment: string;
}

export interface SshConfigHost {
  alias: string;
  hostName: string | null;
  user: string | null;
  port: number | null;
  identityFile: string | null;
  proxyJump: string | null;
}

export interface SecretStatus {
  password: boolean;
  passphrase: boolean;
  /** True when the active secret is persisted in the OS keychain (vs session RAM). */
  savedInKeychain: boolean;
  /** True when a real persistent OS keychain backend is available on this platform. */
  keychainAvailable: boolean;
}

export type ContainerState =
  | "created"
  | "running"
  | "paused"
  | "restarting"
  | "removing"
  | "exited"
  | "dead"
  | "unknown";

export interface PortMapping {
  ip: string | null;
  privatePort: number;
  publicPort: number | null;
  protocol: string;
}

export interface ComposeRef {
  project: string;
  service: string | null;
  workingDir: string | null;
  /** Compose files the project was started from (absolute paths). */
  configFiles: string[];
}

export interface StatsSnapshot {
  cpuPercent: number;
  memUsedBytes: number;
  memLimitBytes: number;
}

export interface ContainerSummary {
  id: string;
  name: string;
  image: string;
  /** `sha256:…` of the image the container runs. */
  imageId: string;
  state: ContainerState;
  status: string;
  exitCode: number | null;
  created: number;
  ports: PortMapping[];
  compose: ComposeRef | null;
  stats: StatsSnapshot | null;
  /** Named and anonymous volumes it mounts. */
  volumes: VolumeMount[];
  /** Networks it is attached to, running or not. */
  networks: ContainerNetwork[];
}

export interface ContainerNetwork {
  name: string;
  /** Empty for a stopped container that joined after it stopped: match by name. */
  networkId: string;
  /** IPv4 address while it runs. */
  ip: string | null;
}

export interface VolumeMount {
  name: string;
  /** Path inside the container. */
  destination: string;
  readOnly: boolean;
}

export interface ContainerGroup {
  project: string | null;
  workingDir: string | null;
  configFiles: string[];
  running: number;
  containers: ContainerSummary[];
}

export interface ImageSummary {
  id: string;
  /** `repo:tag` names; empty or `<none>:<none>` for a dangling image. */
  tags: string[];
  size: number;
  created: number;
  containers: number | null;
}

export interface DiskPart {
  count: number;
  size: number;
  reclaimable: number;
}

export interface DiskUsage {
  images: DiskPart;
  containers: DiskPart;
  volumes: DiskPart;
  buildCache: DiskPart;
}

export interface DockerEvent {
  time: number;
  timeNano: string | null;
  kind: string;
  action: string;
  actorId: string;
  name: string;
  exitCode: number | null;
  attributes: Record<string, string>;
}

export interface EventsQuery {
  windowSecs?: number | null;
  since?: number | null;
  afterNano?: string | null;
  kinds?: string[];
  includeNoisy?: boolean;
  /** Read what the recorder saved instead of the daemon's memory. */
  stored?: boolean;
  limit?: number | null;
}

export interface EventsPage {
  events: DockerEvent[];
  serverTime: number;
  truncated: boolean;
  hiddenNoisy: number;
}

export type EventStoreState = "missing" | "recording" | "stopped" | "failing";

/** The container that saves important events on the server. */
export interface EventStoreStatus {
  state: EventStoreState;
  hasVolume: boolean;
  error: string | null;
}

export interface FsUsage {
  path: string;
  mount: string;
  total: number;
  used: number;
}

export interface HostStats {
  cpuPercent: number | null;
  memTotal: number | null;
  memUsed: number | null;
  disk: FsUsage | null;
}

export interface CommandError {
  code: "notConnected" | "serverNotFound" | "storage" | "docker" | "invalid" | string;
  message: string;
  /** Form field the error is about (code "invalid"). */
  field?: string;
  /** Fingerprint presented by the server (hostKeyUnknown / hostKeyChanged). */
  hostKey?: string;
}

// ----- one container (crates/nem-core/src/detail.rs) -----

export type ContainerAction = "start" | "stop" | "restart" | "kill" | "pause" | "unpause";

export interface MountInfo {
  kind: string;
  name: string | null;
  source: string;
  destination: string;
  readOnly: boolean;
}

export interface NetworkAttachment {
  name: string;
  ip: string | null;
  gateway: string | null;
  mac: string | null;
  aliases: string[];
}

export interface ContainerDetail {
  id: string;
  name: string;
  image: string;
  imageId: string;
  state: ContainerState;
  startedAt: number | null;
  finishedAt: number | null;
  exitCode: number | null;
  oomKilled: boolean;
  error: string | null;
  health: string | null;
  restartCount: number;
  restartPolicy: string;
  created: number;
  command: string;
  workingDir: string | null;
  user: string | null;
  hostname: string | null;
  tty: boolean;
  /** `KEY=value`; may hold secrets, so the UI masks values. */
  env: string[];
  labels: Record<string, string>;
  ports: PortMapping[];
  mounts: MountInfo[];
  networks: NetworkAttachment[];
  compose: ComposeRef | null;
  memoryLimit: number | null;
  cpuLimit: number | null;
  /** Whole inspect document, pretty-printed. */
  raw: string;
}

export interface LogLine {
  stream: "stdout" | "stderr";
  /** RFC 3339, fixed nanoseconds, UTC: compares as a string. */
  ts: string | null;
  text: string;
}

export interface LogsQuery {
  tail: number | null;
  /** Only lines after this LogLine.ts (following). */
  after: string | null;
  /** Unix seconds. */
  since: number | null;
}

/** One stats sample; counters are cumulative. */
export interface ContainerStats {
  readMs: number;
  cpuPercent: number | null;
  cpuTotal: number;
  systemCpu: number;
  onlineCpus: number;
  memUsed: number;
  memLimit: number;
  netRx: number;
  netTx: number;
  blkRead: number;
  blkWrite: number;
  pids: number | null;
}

export interface ImageLayer {
  created: number;
  /** Dockerfile step, e.g. `RUN /bin/sh -c apt-get install …`. */
  createdBy: string;
  size: number;
  comment: string | null;
}

export interface ImageDetail {
  id: string;
  tags: string[];
  digests: string[];
  created: number;
  size: number;
  /** `linux/amd64`, `linux/arm64/v8`, … */
  platform: string;
  author: string | null;
  entrypoint: string[];
  cmd: string[];
  workingDir: string | null;
  user: string | null;
  /** `KEY=value`; may hold secrets, so the UI masks values. */
  env: string[];
  exposedPorts: string[];
  volumes: string[];
  labels: Record<string, string>;
  layerCount: number;
  /** Build steps, newest first. */
  history: ImageLayer[];
  raw: string;
}

export interface PullResult {
  /** With the tag filled in (`nginx` → `nginx:latest`). */
  reference: string;
  status: string;
  upToDate: boolean;
}

export interface ImagesRemoved {
  untagged: string[];
  deleted: string[];
  /** Bytes freed; only prune reports it. */
  spaceReclaimed: number;
}

// ----- volumes (crates/nem-core/src/volume.rs) -----

export interface VolumeSummary {
  name: string;
  driver: string;
  mountpoint: string;
  /** Unix seconds; 0 when unknown. */
  created: number;
  scope: string;
  labels: Record<string, string>;
  composeProject: string | null;
  anonymous: boolean;
}

export interface VolumeUsage {
  name: string;
  size: number | null;
  refCount: number | null;
}

export interface VolumeDetail extends VolumeSummary {
  options: Record<string, string>;
  raw: string;
}

export interface VolumeCreate {
  name: string | null;
  driver: string | null;
  labels: Record<string, string>;
  driverOpts: Record<string, string>;
}

export interface VolumesRemoved {
  deleted: string[];
  spaceReclaimed: number;
}

// ----- networks (crates/nem-core/src/network.rs) -----

export interface IpamPool {
  subnet: string | null;
  gateway: string | null;
  ipRange: string | null;
}

export interface NetworkSummary {
  id: string;
  name: string;
  /** bridge, host, null, overlay, macvlan, ipvlan or a plugin. */
  driver: string;
  scope: string;
  /** Unix seconds; 0 when unknown. */
  created: number;
  internal: boolean;
  attachable: boolean;
  ipv6: boolean;
  pools: IpamPool[];
  labels: Record<string, string>;
  composeProject: string | null;
  /** Made by Docker itself (bridge, host, none, ingress, docker_gwbridge). */
  builtin: boolean;
}

export interface NetworkEndpoint {
  containerId: string;
  name: string;
  /** CIDR form, 172.20.0.4/16. */
  ipv4: string | null;
  ipv6: string | null;
  mac: string | null;
}

export interface NetworkDetail extends NetworkSummary {
  ipamDriver: string;
  options: Record<string, string>;
  /** Running containers only. */
  endpoints: NetworkEndpoint[];
  raw: string;
}

export interface NetworkCreate {
  name: string;
  /** null: bridge. */
  driver: string | null;
  internal: boolean;
  attachable: boolean;
  ipv6: boolean;
  subnet: string | null;
  gateway: string | null;
  ipRange: string | null;
  labels: Record<string, string>;
  options: Record<string, string>;
}

export interface NetworkConnect {
  container: string;
  aliases: string[];
  ipv4: string | null;
}

export interface NetworksRemoved {
  deleted: string[];
}

export type RestartPolicy = "no" | "always" | "unless-stopped" | "on-failure";

export interface PortPublish {
  /** null: every address of the host. */
  hostIp: string | null;
  /** null: the daemon picks a free port. */
  hostPort: number | null;
  containerPort: number;
  protocol: "tcp" | "udp" | "sctp";
}

export interface RunMount {
  kind: "volume" | "bind";
  /** Volume name or host path. */
  source: string;
  target: string;
  readOnly: boolean;
}

/** `docker run` settings. */
export interface ContainerRun {
  image: string;
  name: string | null;
  /** Empty: the image's own. */
  entrypoint: string[];
  command: string[];
  /** `KEY=value`; may hold secrets. */
  env: string[];
  ports: PortPublish[];
  mounts: RunMount[];
  /** null: bridge. */
  network: string | null;
  restart: RestartPolicy;
  /** Bytes. */
  memory: number | null;
  cpus: number | null;
  user: string | null;
  workingDir: string | null;
  labels: Record<string, string>;
  interactive: boolean;
  autoRemove: boolean;
  /** Pull even when the host has the image. */
  pull: boolean;
}

export interface RunResult {
  id: string;
  name: string;
  warnings: string[];
}

/** A Compose project as commands address it. */
export interface ComposeProject {
  name: string;
  workingDir: string;
  /** Empty when the labels did not say: Compose finds the file itself. */
  configFiles: string[];
}

export type ComposeAction = "up" | "pull" | "restart" | "stop" | "down";

export interface ComposeRun {
  action: ComposeAction;
  /** As a user would type it, e.g. `docker compose up -d`. */
  command: string;
  ok: boolean;
  exitCode: number | null;
  output: string;
  /** Only the end of a long output is kept. */
  truncated: boolean;
  durationMs: number;
  finishedAt: number;
}

export type ComposeFileKind = "config" | "env";

export interface ComposeFile {
  path: string;
  kind: ComposeFileKind;
  /** false: a `.env` not created yet. */
  exists: boolean;
  content: string;
  /** Sent back on save so a file changed on the server is not overwritten. */
  version: string;
}

export interface ComposeSave {
  path: string;
  content: string;
  baseVersion: string;
}

export interface ComposeSaved {
  file: ComposeFile;
  /** Copy of the previous content; null for a new file. */
  backup: string | null;
}

export interface ComposeCheck {
  ok: boolean;
  output: string;
}

export type FileKind = "file" | "dir" | "symlink" | "other";

/** Mirrors `nem_core::FileEntry`. */
export interface FileEntry {
  name: string;
  kind: FileKind;
  size: number;
  /** Unix seconds. */
  mtime: number;
  /** Permission bits. */
  mode: number;
  owner: string;
  group: string;
  linkTarget: string | null;
  /** What a symlink leads to; null when broken or not known. */
  linkKind: FileKind | null;
}

export interface DirListing {
  path: string;
  /** Directories first, then by name. */
  entries: FileEntry[];
  truncated: boolean;
  /** Read from an archive: the container is stopped or has no shell. */
  viaArchive: boolean;
}

export interface FileContent {
  /** Path of the file itself, after following symlinks. */
  path: string;
  size: number;
  /** null for a binary file. */
  text: string | null;
  truncated: boolean;
}

/** A file on this computer picked to upload; the backend keeps its path. */
export interface PickedFile {
  id: string;
  name: string;
  size: number;
}

/** A login pulls on one server use; the password never reaches the UI. */
export interface RegistryLogin {
  registry: string;
  username: string;
  /** In the OS keychain; otherwise only until the app quits. */
  saved: boolean;
}

/** `host` is as the server sees it; `name` is a container's. */
export type ForwardTarget =
  | { kind: "host"; host: string; port: number }
  | { kind: "container"; name: string; port: number };

/** A port on this computer that leads through a server's SSH connection. */
export interface PortForward {
  id: number;
  serverId: ServerId;
  localPort: number;
  target: ForwardTarget;
  enabled: boolean;
}

export interface PortForwardView extends PortForward {
  /** `waiting`: enabled, but the server is not connected. */
  state: "off" | "waiting" | "listening" | "failed";
  /** Connections open right now. */
  connections: number;
  /** Why the port is not open, or what went wrong with the latest connection. */
  error: { code: string; message: string } | null;
}

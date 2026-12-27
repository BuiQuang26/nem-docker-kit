import { invoke } from "@tauri-apps/api/core";

import { mockInvoke } from "./mock";
import type {
  AgentKey,
  ComposeAction,
  ComposeCheck,
  ComposeFile,
  ComposeProject,
  ComposeRun,
  ComposeSave,
  ComposeSaved,
  ContainerAction,
  ContainerDetail,
  ContainerGroup,
  ContainerRun,
  ContainerStats,
  DirListing,
  DiskUsage,
  DockerEvent,
  EventStoreStatus,
  EventsPage,
  EventsQuery,
  FileContent,
  ForwardTarget,
  HostStats,
  ImageDetail,
  ImageSummary,
  ImagesRemoved,
  LogLine,
  LogsQuery,
  NetworkConnect,
  NetworkCreate,
  NetworkDetail,
  NetworkSummary,
  NetworksRemoved,
  PortForwardView,
  ProbeReport,
  PullResult,
  RegistryLogin,
  RunResult,
  SecretStatus,
  ServerId,
  ServerInput,
  ServerListItem,
  ServerOverview,
  ServerProfile,
  SshConfigHost,
  VolumeCreate,
  VolumeDetail,
  VolumeSummary,
  VolumeUsage,
  VolumesRemoved,
} from "./types";

// Outside the Tauri window (plain `npm run dev` in a browser) there is no
// backend, so fall back to the same sample data the Rust mock serves.
const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  return inTauri ? invoke<T>(cmd, args) : mockInvoke<T>(cmd, args);
}

export const api = {
  listServers: () => call<ServerListItem[]>("list_servers"),
  serverOverview: (serverId: ServerId) => call<ServerOverview>("server_overview", { serverId }),
  listContainerGroups: (serverId: ServerId) =>
    call<ContainerGroup[]>("list_container_groups", { serverId }),
  listImages: (serverId: ServerId) => call<ImageSummary[]>("list_images", { serverId }),
  diskUsage: (serverId: ServerId) => call<DiskUsage>("disk_usage", { serverId }),
  recentEvents: (serverId: ServerId, stored: boolean) =>
    call<DockerEvent[]>("recent_events", { serverId, stored }),
  listEvents: (serverId: ServerId, query: EventsQuery) =>
    call<EventsPage>("list_events", { serverId, query }),
  eventStoreStatus: (serverId: ServerId) =>
    call<EventStoreStatus>("event_store_status", { serverId }),
  installEventStore: (serverId: ServerId) =>
    call<EventStoreStatus>("install_event_store", { serverId }),
  removeEventStore: (serverId: ServerId, deleteEvents: boolean) =>
    call<void>("remove_event_store", { serverId, deleteEvents }),
  hostStats: (serverId: ServerId) => call<HostStats>("host_stats", { serverId }),
  containerAction: (serverId: ServerId, containerId: string, action: ContainerAction) =>
    call<void>("container_action", { serverId, containerId, action }),
  removeContainer: (serverId: ServerId, containerId: string, force: boolean, volumes: boolean) =>
    call<void>("remove_container", { serverId, containerId, force, volumes }),
  runContainer: (serverId: ServerId, spec: ContainerRun) =>
    call<RunResult>("run_container", { serverId, spec }),
  inspectContainer: (serverId: ServerId, containerId: string) =>
    call<ContainerDetail>("inspect_container", { serverId, containerId }),
  containerLogs: (serverId: ServerId, containerId: string, query: LogsQuery) =>
    call<LogLine[]>("container_logs", { serverId, containerId, query }),
  containerStats: (serverId: ServerId, containerId: string) =>
    call<ContainerStats>("container_stats", { serverId, containerId }),
  listContainerFiles: (serverId: ServerId, containerId: string, path: string) =>
    call<DirListing>("list_container_files", { serverId, containerId, path }),
  readContainerFile: (serverId: ServerId, containerId: string, path: string) =>
    call<FileContent>("read_container_file", { serverId, containerId, path }),
  inspectImage: (serverId: ServerId, image: string) =>
    call<ImageDetail>("inspect_image", { serverId, image }),
  pullImage: (serverId: ServerId, reference: string) =>
    call<PullResult>("pull_image", { serverId, reference }),
  registryLogins: (serverId: ServerId) => call<RegistryLogin[]>("list_registry_logins", { serverId }),
  registryLogin: (
    serverId: ServerId,
    login: { registry: string; username: string; password: string; save: boolean },
  ) => call<RegistryLogin>("registry_login", { serverId, ...login }),
  registryLogout: (serverId: ServerId, registry: string) =>
    call<void>("registry_logout", { serverId, registry }),
  listPortForwards: () => call<PortForwardView[]>("list_port_forwards"),
  savePortForward: (forward: {
    id: number | null;
    serverId: ServerId;
    localPort: number;
    target: ForwardTarget;
  }) => call<void>("save_port_forward", forward),
  enablePortForward: (id: number, enabled: boolean) =>
    call<void>("enable_port_forward", { id, enabled }),
  deletePortForward: (id: number) => call<void>("delete_port_forward", { id }),
  removeImage: (serverId: ServerId, image: string, force: boolean) =>
    call<ImagesRemoved>("remove_image", { serverId, image, force }),
  pruneImages: (serverId: ServerId, all: boolean) =>
    call<ImagesRemoved>("prune_images", { serverId, all }),
  listVolumes: (serverId: ServerId) => call<VolumeSummary[]>("list_volumes", { serverId }),
  volumeUsage: (serverId: ServerId) => call<VolumeUsage[]>("volume_usage", { serverId }),
  inspectVolume: (serverId: ServerId, name: string) =>
    call<VolumeDetail>("inspect_volume", { serverId, name }),
  createVolume: (serverId: ServerId, spec: VolumeCreate) =>
    call<VolumeDetail>("create_volume", { serverId, spec }),
  removeVolume: (serverId: ServerId, name: string) =>
    call<void>("remove_volume", { serverId, name }),
  pruneVolumes: (serverId: ServerId, all: boolean) =>
    call<VolumesRemoved>("prune_volumes", { serverId, all }),
  listNetworks: (serverId: ServerId) => call<NetworkSummary[]>("list_networks", { serverId }),
  inspectNetwork: (serverId: ServerId, network: string) =>
    call<NetworkDetail>("inspect_network", { serverId, network }),
  createNetwork: (serverId: ServerId, spec: NetworkCreate) =>
    call<NetworkDetail>("create_network", { serverId, spec }),
  removeNetwork: (serverId: ServerId, network: string) =>
    call<void>("remove_network", { serverId, network }),
  connectNetwork: (serverId: ServerId, network: string, spec: NetworkConnect) =>
    call<void>("connect_network", { serverId, network, spec }),
  disconnectNetwork: (serverId: ServerId, network: string, container: string, force: boolean) =>
    call<void>("disconnect_network", { serverId, network, container, force }),
  pruneNetworks: (serverId: ServerId) => call<NetworksRemoved>("prune_networks", { serverId }),
  listComposeFiles: (serverId: ServerId, project: ComposeProject) =>
    call<ComposeFile[]>("list_compose_files", { serverId, project }),
  checkComposeFile: (serverId: ServerId, project: ComposeProject, path: string, content: string) =>
    call<ComposeCheck>("check_compose_file", { serverId, project, path, content }),
  saveComposeFile: (serverId: ServerId, project: ComposeProject, save: ComposeSave) =>
    call<ComposeSaved>("save_compose_file", { serverId, project, save }),
  runCompose: (serverId: ServerId, project: ComposeProject, action: ComposeAction) =>
    call<ComposeRun>("run_compose", { serverId, project, action }),
  connectServer: (serverId: ServerId) => call<ServerOverview>("connect_server", { serverId }),
  disconnectServer: (serverId: ServerId) => call<void>("disconnect_server", { serverId }),
  testConnection: (input: ServerInput) => call<ProbeReport>("test_connection", { input }),
  saveServer: (input: ServerInput) => call<ServerProfile>("save_server", { input }),
  deleteServer: (serverId: ServerId) => call<void>("delete_server", { serverId }),
  trustHostKey: (serverId: ServerId, fingerprint: string) =>
    call<void>("trust_host_key", { serverId, fingerprint }),
  serverSecretStatus: (serverId: ServerId | null) =>
    call<SecretStatus>("server_secret_status", { serverId }),
  listAgentKeys: () => call<AgentKey[]>("list_agent_keys"),
  importSshConfig: () => call<SshConfigHost[]>("import_ssh_config"),
};

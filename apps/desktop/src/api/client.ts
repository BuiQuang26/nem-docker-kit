import { invoke } from "@tauri-apps/api/core";

import { mockInvoke } from "./mock";
import type { ContainerGroup, ServerId, ServerListItem, ServerOverview } from "./types";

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
};

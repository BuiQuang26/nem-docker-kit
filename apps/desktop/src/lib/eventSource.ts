import type { ServerId } from "../api/types";

/** `ram`: the daemon's own short memory. `stored`: the events the recorder saved. */
export type EventSourceKind = "ram" | "stored";

const key = (serverId: ServerId) => `nem.eventSource.${serverId}`;

/** The source the user picked for this server. */
export function readEventSource(serverId: ServerId): EventSourceKind {
  try {
    return window.localStorage.getItem(key(serverId)) === "stored" ? "stored" : "ram";
  } catch {
    return "ram";
  }
}

export function writeEventSource(serverId: ServerId, source: EventSourceKind) {
  try {
    if (source === "stored") window.localStorage.setItem(key(serverId), source);
    else window.localStorage.removeItem(key(serverId));
  } catch {
    // Ignore storage access errors.
  }
}

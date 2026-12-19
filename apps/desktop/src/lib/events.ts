import type { DockerEvent } from "../api/types";

export type EventTone = "danger" | "warn" | "ok" | null;

/** Severity tone of a Docker event action for badges and filtering. */
export function eventTone(e: DockerEvent): EventTone {
  const a = e.action;
  if (
    a === "oom" ||
    a.includes("unhealthy") ||
    a === "kill" ||
    a === "destroy" ||
    a === "delete" ||
    (a === "die" && e.exitCode != null && e.exitCode !== 0)
  ) {
    return "danger";
  }
  if (
    a === "restart" ||
    a === "stop" ||
    a === "pause" ||
    a === "disconnect" ||
    a === "unmount" ||
    a === "untag" ||
    a === "die"
  ) {
    return "warn";
  }
  if (
    a === "start" ||
    a === "create" ||
    a === "pull" ||
    a === "unpause" ||
    a === "connect" ||
    a === "mount" ||
    a === "reload" ||
    a.includes("healthy")
  ) {
    return "ok";
  }
  return null;
}

/** Whether an event represents an error or warning worth flagging during incidents. */
export function isProblemEvent(e: DockerEvent): boolean {
  const tone = eventTone(e);
  return tone === "danger" || tone === "warn";
}

/** Stable unique key for deduplication and row expansion. */
export function eventKey(e: DockerEvent): string {
  return `${e.timeNano ?? e.time}|${e.kind}|${e.action}|${e.actorId}|${e.name}`;
}

/** Compact timestamp: "10:21:08" today, otherwise "19/12 10:21:08". */
export function formatEventTime(unix: number, locale: string, now = new Date()): string {
  const d = new Date(unix * 1000);
  const sameDay =
    d.getFullYear() === now.getFullYear() &&
    d.getMonth() === now.getMonth() &&
    d.getDate() === now.getDate();
  const time = d.toLocaleTimeString(locale, {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
  if (sameDay) return time;
  const date = d.toLocaleDateString(locale, { day: "2-digit", month: "2-digit" });
  return `${date} ${time}`;
}

/** Compares two decimal nanosecond timestamp strings accurately without float64 loss. */
export function compareNano(a: string, b: string): number {
  if (a.length !== b.length) return a.length - b.length;
  return a < b ? -1 : a > b ? 1 : 0;
}

/** Full local timestamp with optional sub-second precision for tooltips and inspector. */
export function formatEventFullTime(unix: number, timeNano: string | null, locale: string): string {
  const subsec = timeNano && timeNano.length > 9 ? timeNano.slice(-9, -6) : null;
  const ms = subsec ? Number(subsec) : 0;
  const d = new Date(unix * 1000 + (Number.isFinite(ms) ? ms : 0));
  const base = d.toLocaleString(locale, {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  });
  return subsec ? `${base}.${subsec}` : base;
}

/** Concise inline detail tags extracted from event attributes. */
export function eventSummaryParts(e: DockerEvent): string[] {
  const parts: string[] = [];
  const attrs = e.attributes;
  if (e.exitCode != null) parts.push(`exit ${e.exitCode}`);
  if (attrs.signal) parts.push(`signal ${attrs.signal}`);
  if (attrs.image && attrs.image !== e.name) parts.push(attrs.image);
  if (attrs["com.docker.compose.project"]) {
    const svc = attrs["com.docker.compose.service"];
    parts.push(svc ? `${attrs["com.docker.compose.project"]}/${svc}` : attrs["com.docker.compose.project"]);
  }
  if (attrs.container && attrs.container !== e.name) parts.push(`container: ${attrs.container}`);
  if (attrs.destination) parts.push(attrs.destination);
  if (attrs.type && e.kind === "network") parts.push(attrs.type);
  if (attrs.driver && e.kind === "volume") parts.push(attrs.driver);
  return parts;
}

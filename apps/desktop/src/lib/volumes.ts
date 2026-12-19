import type { ContainerSummary, VolumeMount } from "../api/types";

/** Docker's rule for volume names (same as nem-core `is_valid_volume_name`). */
export function isValidVolumeName(s: string): boolean {
  return /^[A-Za-z0-9][A-Za-z0-9_.-]{1,254}$/.test(s);
}

/** Anonymous volumes are named by 64 hex chars: show the first 12. */
export function shortVolumeName(name: string): string {
  return /^[0-9a-f]{64}$/.test(name) ? `${name.slice(0, 12)}…` : name;
}

const BUSY_STATES = new Set(["running", "restarting", "paused"]);

export interface VolumeUser {
  container: ContainerSummary;
  mount: VolumeMount;
}

/** Containers per volume name, and how many of them are running. */
export function usersByVolume(containers: ContainerSummary[] | undefined) {
  const map = new Map<string, { all: VolumeUser[]; running: number }>();
  for (const c of containers ?? []) {
    for (const mount of c.volumes ?? []) {
      const entry = map.get(mount.name) ?? { all: [], running: 0 };
      entry.all.push({ container: c, mount });
      if (BUSY_STATES.has(c.state)) entry.running++;
      map.set(mount.name, entry);
    }
  }
  return map;
}

/**
 * `key=value` per line (blank lines and `#` comments skipped). Returns the
 * 1-based number of the first bad line instead when a line has no key.
 */
export function parseKeyValues(text: string): { values: Record<string, string> } | { badLine: number } {
  const values: Record<string, string> = {};
  const lines = text.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trim();
    if (!line || line.startsWith("#")) continue;
    const eq = line.indexOf("=");
    const key = (eq < 0 ? line : line.slice(0, eq)).trim();
    if (!key || /\s/.test(key)) return { badLine: i + 1 };
    values[key] = eq < 0 ? "" : line.slice(eq + 1).trim();
  }
  return { values };
}

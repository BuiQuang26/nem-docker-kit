import type { ComposeProject, ContainerGroup, ContainerState, ContainerSummary } from "../api/types";

/** The project a group of containers belongs to, when its labels say enough. */
export function projectOf(group: Pick<ContainerGroup, "project" | "workingDir" | "configFiles">): ComposeProject | null {
  if (!group.project || !group.workingDir) return null;
  return { name: group.project, workingDir: group.workingDir, configFiles: group.configFiles };
}

/** States that hold resources and count as "up". */
const UP: ReadonlySet<ContainerState> = new Set(["running", "restarting", "paused"]);

export type StackHealth = "running" | "partial" | "stopped" | "empty";

export interface StackSummary {
  health: StackHealth;
  running: number;
  total: number;
  /** Containers restarting in a loop, dead, or exited with an error. */
  failing: ContainerSummary[];
}

export function summarize(containers: ContainerSummary[]): StackSummary {
  const running = containers.filter((c) => c.state === "running").length;
  const up = containers.filter((c) => UP.has(c.state)).length;
  const failing = containers.filter(
    (c) => c.state === "restarting" || c.state === "dead" || (c.state === "exited" && (c.exitCode ?? 0) !== 0),
  );
  const health: StackHealth =
    containers.length === 0
      ? "empty"
      : running === containers.length
        ? "running"
        : up === 0
          ? "stopped"
          : "partial";
  return { health, running, total: containers.length, failing };
}

/** Containers by Compose service, services sorted by name. */
export function byService(containers: ContainerSummary[]): [string, ContainerSummary[]][] {
  const map = new Map<string, ContainerSummary[]>();
  for (const c of containers) {
    const key = c.compose?.service ?? c.name;
    map.set(key, [...(map.get(key) ?? []), c]);
  }
  return [...map.entries()].sort(([a], [b]) => a.localeCompare(b));
}

/** A path shown relative to the project directory when it lies inside it. */
export function shortPath(path: string, workingDir: string): string {
  const dir = workingDir.replace(/\/+$/, "") + "/";
  return path.startsWith(dir) ? path.slice(dir.length) : path;
}

export interface DiffLine {
  kind: "same" | "add" | "del";
  text: string;
  /** Line number in the old (del/same) or new (add/same) text. */
  oldNo: number | null;
  newNo: number | null;
}

/** Above this many line pairs, show the whole file as replaced. */
const MAX_DIFF_CELLS = 4_000_000;

/** Line diff of `before` → `after` (longest common subsequence). */
export function lineDiff(before: string, after: string): DiffLine[] {
  const a = before.split("\n");
  const b = after.split("\n");
  // Same lines at both ends need no table.
  let head = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) head++;
  let tail = 0;
  while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++;
  const midA = a.slice(head, a.length - tail);
  const midB = b.slice(head, b.length - tail);

  const out: DiffLine[] = [];
  const same = (i: number, j: number) => out.push({ kind: "same", text: a[i], oldNo: i + 1, newNo: j + 1 });
  for (let i = 0; i < head; i++) same(i, i);

  const n = midA.length;
  const m = midB.length;
  if (n * m > MAX_DIFF_CELLS) {
    midA.forEach((text, i) => out.push({ kind: "del", text, oldNo: head + i + 1, newNo: null }));
    midB.forEach((text, j) => out.push({ kind: "add", text, oldNo: null, newNo: head + j + 1 }));
  } else {
    // lcs[i][j]: common length of midA[i..] and midB[j..].
    const lcs = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1));
    for (let i = n - 1; i >= 0; i--)
      for (let j = m - 1; j >= 0; j--)
        lcs[i][j] = midA[i] === midB[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
    let i = 0;
    let j = 0;
    while (i < n || j < m) {
      if (i < n && j < m && midA[i] === midB[j]) {
        same(head + i, head + j);
        i++;
        j++;
      } else if (i < n && (j === m || lcs[i + 1][j] >= lcs[i][j + 1])) {
        out.push({ kind: "del", text: midA[i], oldNo: head + i + 1, newNo: null });
        i++;
      } else {
        out.push({ kind: "add", text: midB[j], oldNo: null, newNo: head + j + 1 });
        j++;
      }
    }
  }
  for (let k = tail; k > 0; k--) same(a.length - k, b.length - k);
  return out;
}

/** Changed line counts of a diff. */
export function diffStats(diff: DiffLine[]): { added: number; removed: number } {
  return {
    added: diff.filter((d) => d.kind === "add").length,
    removed: diff.filter((d) => d.kind === "del").length,
  };
}

/**
 * Lines worth showing: changes with `context` lines around them; runs of
 * unchanged lines in between become one `skip` entry.
 */
export function withContext(diff: DiffLine[], context = 3): (DiffLine | { kind: "skip"; count: number })[] {
  const keep = diff.map(() => false);
  diff.forEach((d, i) => {
    if (d.kind === "same") return;
    for (let k = Math.max(0, i - context); k <= Math.min(diff.length - 1, i + context); k++) keep[k] = true;
  });
  const out: (DiffLine | { kind: "skip"; count: number })[] = [];
  let skipped = 0;
  diff.forEach((d, i) => {
    if (keep[i]) {
      if (skipped) out.push({ kind: "skip", count: skipped });
      skipped = 0;
      out.push(d);
    } else skipped++;
  });
  if (skipped) out.push({ kind: "skip", count: skipped });
  return out;
}

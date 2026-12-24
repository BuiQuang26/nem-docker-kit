import type { FileEntry } from "../api/types";

export function joinPath(dir: string, name: string): string {
  return `${dir.replace(/\/+$/, "")}/${name}`;
}

export function parentOf(path: string): string {
  return path.slice(0, path.lastIndexOf("/")) || "/";
}

/** An absolute path without `.`, `..` or double slashes; `input` may be
 *  relative to `dir`. */
export function resolvePath(dir: string, input: string): string {
  const parts: string[] = [];
  for (const p of (input.startsWith("/") ? input : joinPath(dir, input)).split("/")) {
    if (p === "..") parts.pop();
    else if (p && p !== ".") parts.push(p);
  }
  return `/${parts.join("/")}`;
}

/** `drwxr-xr-x`, as `ls -l` shows it. */
export function formatMode(e: Pick<FileEntry, "kind" | "mode">): string {
  let s = { dir: "d", symlink: "l", file: "-", other: "?" }[e.kind];
  for (const [shift, special, ch] of [
    [6, 0o4000, "s"],
    [3, 0o2000, "s"],
    [0, 0o1000, "t"],
  ] as const) {
    const bits = e.mode >> shift;
    s += bits & 4 ? "r" : "-";
    s += bits & 2 ? "w" : "-";
    s += e.mode & special ? (bits & 1 ? ch : ch.toUpperCase()) : bits & 1 ? "x" : "-";
  }
  return s;
}

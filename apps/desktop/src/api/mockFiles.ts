// Sample files for the browser preview. Mirrors crates/nem-docker/src/mock_files.rs.

import { joinPath, resolvePath } from "../lib/files";
import type { CommandError, DirListing, FileContent, FileEntry, FileKind, PickedFile } from "./types";

type Node = { kind: "dir" } | { kind: "file"; text: string | null; size: number; mode: number } | { kind: "symlink"; to: string };

const fail = (code: string, message: string): CommandError => ({ code, message });
const file = (text: string, mode = 0o644): Node => ({ kind: "file", text, size: new TextEncoder().encode(text).length, mode });

function sample(): Map<string, Node> {
  const tree = new Map<string, Node>();
  for (const d of ["/", "/app", "/app/config", "/empty", "/etc", "/run", "/tmp", "/usr", "/usr/bin", "/var", "/var/log"])
    tree.set(d, { kind: "dir" });
  tree.set("/app/server.js", file('import http from "node:http";\n\nhttp.createServer((_, res) => res.end("ok")).listen(8080);\n'));
  tree.set("/app/package.json", file('{\n  "name": "sample",\n  "type": "module"\n}\n'));
  tree.set("/app/config/default.yml", file("log:\n  level: info\n", 0o640));
  tree.set("/app/current.yml", { kind: "symlink", to: "config/default.yml" });
  tree.set("/app/missing", { kind: "symlink", to: "/nowhere" });
  tree.set("/etc/hostname", file("sample\n"));
  tree.set("/etc/hosts", file("127.0.0.1 localhost\n"));
  tree.set("/usr/bin/node", { kind: "file", text: null, size: 98_400_000, mode: 0o755 });
  tree.set("/var/log/app.log", {
    ...(file(Array.from({ length: 400 }, (_, i) => `2026-12-24T08:00:00Z GET /orders/${i} 200\n`).join("")) as Node & { kind: "file" }),
    size: 5_300_000,
  });
  tree.set("/bin", { kind: "symlink", to: "usr/bin" });
  tree.set("/var/run", { kind: "symlink", to: "/run" });
  return tree;
}

const trees = new Map<string, Map<string, Node>>();
function treeOf(id: string) {
  let tree = trees.get(id);
  if (!tree) trees.set(id, (tree = sample()));
  return tree;
}

function real(tree: Map<string, Node>, path: string): string {
  let at = "/";
  for (const part of path.split("/").filter(Boolean)) {
    const next = joinPath(at, part);
    const node = tree.get(next);
    at = node?.kind === "symlink" ? resolvePath(at, node.to) : next;
  }
  return at;
}

export function mockList(id: string, path: string, stopped: boolean): DirListing {
  const tree = treeOf(id);
  const dir = real(tree, path);
  const node = tree.get(dir);
  if (!node) throw fail("dockerNotFound", `no such file or directory: ${path}`);
  if (node.kind !== "dir") throw fail("docker", `Docker API returned 400: ${path} is not a directory`);
  const prefix = joinPath(dir, "");
  const entries = [...tree]
    .filter(([p]) => p.startsWith(prefix) && p !== "/" && !p.slice(prefix.length).includes("/"))
    .map(([p, n]): FileEntry => {
      const to = n.kind === "symlink" ? tree.get(real(tree, p)) : undefined;
      return {
        name: p.slice(prefix.length),
        kind: n.kind,
        size: n.kind === "file" ? n.size : n.kind === "dir" ? 4096 : n.to.length,
        mtime: 1_766_000_000,
        mode: n.kind === "file" ? n.mode : n.kind === "dir" ? 0o755 : 0o777,
        owner: stopped ? "0" : "root",
        group: stopped ? "0" : "root",
        linkTarget: n.kind === "symlink" ? n.to : null,
        linkKind: stopped ? null : ((to?.kind ?? null) as FileKind | null),
      };
    });
  const isDir = (e: FileEntry) => e.kind === "dir" || e.linkKind === "dir";
  entries.sort((a, b) => Number(isDir(b)) - Number(isDir(a)) || a.name.localeCompare(b.name));
  return { path, entries, truncated: false, viaArchive: stopped };
}

function find(id: string, path: string) {
  const tree = treeOf(id);
  const at = real(tree, path);
  const node = tree.get(at);
  if (!node) throw fail("dockerNotFound", `no such file or directory: ${path}`);
  if (node.kind !== "file") throw fail("docker", `Docker API returned 400: ${path} is a directory`);
  return { at, node };
}

export function mockRead(id: string, path: string): FileContent {
  const { at, node } = find(id, path);
  return { path: at, size: node.size, text: node.text, truncated: node.text != null && node.size > 1024 * 1024 };
}

const cancelled = new Set<string>();

async function pretend(id: string, size: number, onProgress: (n: number) => void) {
  for (let i = 0; i <= 10; i++) {
    if (cancelled.delete(id)) throw fail("cancelled", "cancelled");
    onProgress(Math.round((size * i) / 10));
    await new Promise((r) => setTimeout(r, size > 1024 * 1024 ? 400 : 40));
  }
}

export async function mockDownload(
  at: { containerId: string },
  path: string,
  directory: boolean,
  id: string,
  onProgress: (n: number) => void,
): Promise<string | null> {
  const size = directory ? 2_000_000 : find(at.containerId, path).node.size;
  await pretend(id, size, onProgress);
  return `~/Downloads/${path.split("/").pop() || "root"}${directory ? ".tar" : ""}`;
}

const picks = new Map<string, PickedFile>();

export async function mockPick(): Promise<PickedFile[]> {
  const files = ["hosts", "ghi chú.txt"].map((name, i) => ({ id: `${Date.now()}-${i}`, name, size: 21 }));
  for (const f of files) picks.set(f.id, f);
  return files;
}

export async function mockUpload(
  at: { containerId: string },
  dir: string,
  pickId: string,
  overwrite: boolean,
  id: string,
  onProgress: (n: number) => void,
): Promise<void> {
  const pick = picks.get(pickId)!;
  const tree = treeOf(at.containerId);
  const target = real(tree, joinPath(dir, pick.name));
  if (tree.has(target) && !overwrite) throw fail("fileExists", `${target} already exists`);
  await pretend(id, pick.size, onProgress);
  tree.set(target, file("uploaded from preview"));
}

export async function mockCancel(id: string): Promise<void> {
  cancelled.add(id);
}

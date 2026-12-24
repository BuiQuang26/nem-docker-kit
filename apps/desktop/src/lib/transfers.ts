// Copies between this computer and containers. Kept outside React, so they
// go on (and stay listed) while other screens are open.

import { useSyncExternalStore } from "react";

import { filesApi, type FilePlace } from "../api/files";
import type { CommandError, PickedFile } from "../api/types";

export interface Transfer {
  id: string;
  kind: "download" | "upload";
  name: string;
  /** Container name. */
  container: string;
  /** null when not known ahead (a directory). */
  total: number | null;
  done: number;
  state: "queued" | "running" | "done" | "failed" | "cancelled";
  /** Where a download was saved. */
  savedTo?: string;
  error?: CommandError;
}

export interface TransferPlace extends FilePlace {
  containerName: string;
}

/** Finished copies leave the list on their own after this. */
const KEEP_DONE_MS = 8_000;

let list: Transfer[] = [];
let seq = 0;
const listeners = new Set<() => void>();
const newId = () => `${Date.now()}-${++seq}`;

function set(next: Transfer[]) {
  list = next;
  for (const l of listeners) l();
}
const patch = (id: string, p: Partial<Transfer>) => set(list.map((t) => (t.id === id ? { ...t, ...p } : t)));
const find = (id: string) => list.find((t) => t.id === id);

export const dismissTransfer = (id: string) => set(list.filter((t) => t.id !== id));

export function useTransfers(): Transfer[] {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => list,
  );
}

function finish(id: string, savedTo?: string) {
  patch(id, { state: "done", savedTo });
  setTimeout(() => dismissTransfer(id), KEEP_DONE_MS);
}

function failed(id: string, e: unknown) {
  const error = e as CommandError;
  patch(id, error.code === "cancelled" ? { state: "cancelled" } : { state: "failed", error });
}

export async function download(at: TransferPlace, path: string, directory: boolean, size: number | null) {
  const id = newId();
  const base = path.split("/").pop() || "/";
  const item: Transfer = {
    id,
    kind: "download",
    name: directory && base !== "/" ? `${base}/` : base,
    container: at.containerName,
    total: size,
    done: 0,
    state: "running",
  };
  // Listed once a place to save was chosen.
  const show = () => find(id) || set([...list, item]);
  try {
    const place = { serverId: at.serverId, containerId: at.containerId };
    const savedTo = await filesApi.download(place, path, directory, id, (done) => {
      show();
      patch(id, { done });
    });
    if (savedTo == null) return dismissTransfer(id);
    show();
    finish(id, savedTo);
  } catch (e) {
    show();
    failed(id, e);
  }
}

/** Sends files one after another. Returns those not sent because the
 *  directory has a file of that name. */
export async function upload(
  at: TransferPlace,
  dir: string,
  files: PickedFile[],
  overwrite: boolean,
): Promise<PickedFile[]> {
  const items = files.map(
    (f): Transfer => ({
      id: newId(),
      kind: "upload",
      name: f.name,
      container: at.containerName,
      total: f.size,
      done: 0,
      state: "queued",
    }),
  );
  set([...list, ...items]);
  const exist: PickedFile[] = [];
  for (const [i, f] of files.entries()) {
    const { id } = items[i];
    if (find(id)?.state !== "queued") continue; // cancelled while waiting
    patch(id, { state: "running" });
    try {
      const place = { serverId: at.serverId, containerId: at.containerId };
      await filesApi.upload(place, dir, f.id, overwrite, id, (done) => patch(id, { done }));
      finish(id);
    } catch (e) {
      if ((e as CommandError).code === "fileExists") {
        exist.push(f);
        dismissTransfer(id);
      } else {
        failed(id, e);
      }
    }
  }
  return exist;
}

export function cancelTransfer(id: string) {
  if (find(id)?.state === "queued") patch(id, { state: "cancelled" });
  else void filesApi.cancel(id);
}

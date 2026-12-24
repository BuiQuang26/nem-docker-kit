// Copies between this computer and containers: src-tauri/src/transfer.rs.
// Progress (bytes so far) streams over a Tauri channel.

import { Channel, invoke } from "@tauri-apps/api/core";

import { mockCancel, mockDownload, mockPick, mockUpload } from "./mockFiles";
import type { PickedFile, ServerId } from "./types";

type OnProgress = (bytes: number) => void;

export interface FilePlace {
  serverId: ServerId;
  containerId: string;
}

export interface FilesApi {
  /** Asks where to save. Resolves to that path, or null when the dialog was
   *  closed. The first progress call (0) comes once a place is chosen. */
  download(at: FilePlace, path: string, directory: boolean, id: string, onProgress: OnProgress): Promise<string | null>;
  /** Asks for files; empty when the dialog was closed. */
  pick(): Promise<PickedFile[]>;
  /** Fails with `fileExists` unless `overwrite`; the pick can be used again then. */
  upload(
    at: FilePlace,
    dir: string,
    pickId: string,
    overwrite: boolean,
    id: string,
    onProgress: OnProgress,
  ): Promise<void>;
  cancel(id: string): Promise<void>;
}

function channel(onProgress: OnProgress) {
  const c = new Channel<number>();
  c.onmessage = onProgress;
  return c;
}

const tauriFiles: FilesApi = {
  download: (at, path, directory, transferId, onProgress) =>
    invoke("download_container_file", { ...at, path, directory, transferId, onProgress: channel(onProgress) }),
  pick: () => invoke("pick_upload_files"),
  upload: (at, dir, pickId, overwrite, transferId, onProgress) =>
    invoke("upload_container_file", { ...at, dir, pickId, overwrite, transferId, onProgress: channel(onProgress) }),
  cancel: (transferId) => invoke("cancel_transfer", { transferId }),
};

const mockFiles: FilesApi = {
  download: mockDownload,
  pick: mockPick,
  upload: mockUpload,
  cancel: mockCancel,
};

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const filesApi: FilesApi = inTauri ? tauriFiles : mockFiles;

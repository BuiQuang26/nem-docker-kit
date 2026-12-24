import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import { filesApi } from "../api/files";
import type { CommandError, FileEntry, PickedFile } from "../api/types";
import { formatMode, joinPath, parentOf, resolvePath } from "../lib/files";
import { formatBytes, formatRelative } from "../lib/format";
import { type TransferPlace, download, upload } from "../lib/transfers";
import { Icon } from "./Icon";
import { ModalDialog } from "./Modal";

/** What the Files tab shows; kept by the container page across its tabs. */
export interface FilesPlace {
  dir: string;
  /** File open in the viewer. */
  file: string | null;
}

interface Props {
  at: TransferPlace;
  running: boolean;
  production: boolean;
  place: FilesPlace;
  onPlace: (place: FilesPlace) => void;
}

const isDir = (e: FileEntry) => e.kind === "dir" || e.linkKind === "dir";

export function FilesTab({ at, running, production, place, onPlace }: Props) {
  if (place.file) {
    return (
      <FileViewer at={at} path={place.file} onBack={() => onPlace({ ...place, file: null })} />
    );
  }
  return <Directory at={at} running={running} production={production} place={place} onPlace={onPlace} />;
}

function Directory({ at, running, production, place, onPlace }: Props) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const client = useQueryClient();
  const { serverId, containerId } = at;
  const { dir } = place;
  const [query, setQuery] = useState("");
  const [typed, setTyped] = useState(dir);
  const [error, setError] = useState<CommandError | null>(null);
  const [exist, setExist] = useState<{ dir: string; files: PickedFile[] } | null>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  useEffect(() => {
    setTyped(dir);
    setQuery("");
  }, [dir]);

  const options = (path: string) => ({
    // A stopped container is read another way.
    queryKey: ["files", serverId, containerId, path, running],
    queryFn: () => api.listContainerFiles(serverId, containerId, path),
    retry: false,
  });
  const listing = useQuery(options(dir));
  const data = listing.data;

  const open = (path: string) => onPlace({ dir: path, file: null });
  const view = (path: string) => onPlace({ dir, file: path });
  /** A path that may be a directory or a file. */
  const openAny = async (path: string) => {
    try {
      await client.fetchQuery({ ...options(path), staleTime: 5_000 });
    } catch (e) {
      // 400: there, but not a directory.
      if ((e as CommandError).code === "docker" && mounted.current) return view(path);
    }
    if (mounted.current) open(path);
  };
  const openEntry = (e: FileEntry) => {
    const path = joinPath(dir, e.name);
    if (isDir(e)) open(path);
    else if (e.kind === "symlink" && e.linkKind == null) void openAny(path);
    else view(path);
  };

  const send = async (to: string, files: PickedFile[], overwrite: boolean) => {
    const left = await upload(at, to, files, overwrite);
    void client.invalidateQueries({ queryKey: ["files", serverId, containerId] });
    if (left.length > 0 && mounted.current) setExist({ dir: to, files: left });
  };
  const pick = async () => {
    setError(null);
    try {
      const files = await filesApi.pick();
      if (files.length > 0) await send(dir, files, false);
    } catch (e) {
      setError(e as CommandError);
    }
  };

  const q = query.trim().toLowerCase();
  const rows = data?.entries.filter((e) => !q || e.name.toLowerCase().includes(q)) ?? [];
  const err = listing.error as unknown as CommandError | null;

  return (
    <div className="files">
      <div className="files-bar">
        <button
          type="button"
          className="btn btn-icon"
          disabled={dir === "/"}
          title={t("files.up")}
          aria-label={t("files.up")}
          onClick={() => open(parentOf(dir))}
        >
          <Icon name="chevronUp" />
        </button>
        <form
          className="search files-path"
          onSubmit={(e) => {
            e.preventDefault();
            const path = resolvePath(dir, typed.trim());
            setTyped(path);
            if (path === dir) void listing.refetch();
            else void openAny(path);
          }}
        >
          <input
            className="mono"
            value={typed}
            aria-label={t("files.path")}
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            onChange={(e) => setTyped(e.target.value)}
          />
        </form>
        <label className="search files-filter">
          <Icon name="search" />
          <span className="sr-only">{t("files.filter")}</span>
          <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("files.filter")} />
        </label>
        <button
          type="button"
          className="btn btn-icon"
          title={t("files.refresh")}
          aria-label={t("files.refresh")}
          disabled={listing.isFetching}
          onClick={() => void listing.refetch()}
        >
          <Icon name="refresh" />
        </button>
        <button type="button" className="btn" disabled={!data} onClick={() => void download(at, dir, true, null)}>
          <Icon name="download" />
          {t("files.downloadDir")}
        </button>
        <button type="button" className="btn btn-primary" disabled={!data} onClick={() => void pick()}>
          <Icon name="upload" />
          {t("files.upload")}
        </button>
      </div>

      {error && (
        <div className="banner banner-danger" role="alert">
          <span>{error.message}</span>
          <button type="button" className="btn btn-banner" onClick={() => setError(null)}>
            {t("actions.dismiss")}
          </button>
        </div>
      )}
      {data?.viaArchive && (
        <div className="banner banner-info" role="status">
          {t(running ? "files.noShell" : "files.stopped")}
        </div>
      )}
      {data?.truncated && (
        <div className="banner banner-warn" role="status">
          {t(data.viaArchive ? "files.partial" : "files.tooMany", { count: data.entries.length })}
        </div>
      )}

      {err ? (
        <div className="empty" role="alert">
          <h2>{t(err.code === "dockerNotFound" ? "files.notFound" : "files.listError")}</h2>
          <p className="mono faint">{err.message}</p>
          <p className="empty-actions">
            {dir !== "/" && (
              <button type="button" className="btn" onClick={() => open(parentOf(dir))}>
                {t("files.up")}
              </button>
            )}
            <button type="button" className="btn" onClick={() => void listing.refetch()}>
              {t("errors.retry")}
            </button>
          </p>
        </div>
      ) : !data ? (
        <p className="empty">{t(running ? "loading" : "files.readingArchive")}</p>
      ) : rows.length === 0 ? (
        <p className="empty">{t(q ? "files.noMatch" : "files.empty")}</p>
      ) : (
        <div className="table-wrap">
          <table className="t files-table">
            <thead>
              <tr>
                <th scope="col">{t("files.cols.name")}</th>
                <th scope="col" style={{ width: 96 }}>{t("files.cols.size")}</th>
                <th scope="col" style={{ width: 132 }}>{t("files.cols.modified")}</th>
                <th scope="col" style={{ width: 112 }}>{t("files.cols.mode")}</th>
                <th scope="col" style={{ width: 132 }}>{t("files.cols.owner")}</th>
                <th scope="col" style={{ width: 56 }}>
                  <span className="sr-only">{t("files.download")}</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.map((e) => (
                <tr key={e.name}>
                  <th scope="row" className="mono" title={e.name}>
                    <span className="files-name">
                      <Icon name={isDir(e) ? "folder" : "file"} />
                      {e.kind === "other" ? (
                        <span>{e.name}</span>
                      ) : (
                        <button type="button" className="row-link" onClick={() => openEntry(e)}>
                          {e.name}
                        </button>
                      )}
                      {e.kind === "symlink" && <span className="faint files-link">→ {e.linkTarget ?? "?"}</span>}
                    </span>
                  </th>
                  <td>{e.kind === "file" ? formatBytes(e.size, lang) : "—"}</td>
                  <td title={new Date(e.mtime * 1000).toLocaleString(lang)}>{formatRelative(e.mtime, lang)}</td>
                  <td className="mono" title={e.mode.toString(8).padStart(4, "0")}>{formatMode(e)}</td>
                  <td className="mono">{`${e.owner}:${e.group}`}</td>
                  <td>
                    {(isDir(e) || e.kind === "file" || e.linkKind === "file") && (
                      <button
                        type="button"
                        className="btn btn-icon btn-sm"
                        title={t("files.download")}
                        aria-label={`${t("files.download")}: ${e.name}`}
                        onClick={() =>
                          void download(at, joinPath(dir, e.name), isDir(e), e.kind === "file" ? e.size : null)
                        }
                      >
                        <Icon name="download" />
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {exist && (
        <ModalDialog
          title={t("files.replaceTitle", { count: exist.files.length })}
          onClose={() => setExist(null)}
          onSubmit={(e) => {
            e.preventDefault();
            setExist(null);
            void send(exist.dir, exist.files, true);
          }}
          footer={
            <>
              <span className="spacer" />
              <button type="button" className="btn btn-lg" autoFocus onClick={() => setExist(null)}>
                {t("actions.cancel")}
              </button>
              <button type="submit" className="btn btn-lg btn-danger">
                {t("files.replace")}
              </button>
            </>
          }
        >
          {production && <p className="warn-text">{t("actions.productionWarning")}</p>}
          <p>{t("files.replaceBody", { dir: exist.dir, container: at.containerName })}</p>
          <ul className="confirm-list mono">
            {exist.files.map((f) => (
              <li key={f.id}>{f.name}</li>
            ))}
          </ul>
        </ModalDialog>
      )}
    </div>
  );
}

function FileViewer({ at, path, onBack }: { at: TransferPlace; path: string; onBack: () => void }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const file = useQuery({
    queryKey: ["file", at.serverId, at.containerId, path],
    queryFn: () => api.readContainerFile(at.serverId, at.containerId, path),
    retry: false,
    refetchOnWindowFocus: false,
    // It may hold secrets: not kept once closed.
    gcTime: 0,
  });
  const f = file.data;
  const err = file.error as unknown as CommandError | null;
  return (
    <div className="files">
      <div className="files-bar">
        <button type="button" className="btn" onClick={onBack}>
          {t("files.back")}
        </button>
        <span className="mono files-title">
          {path}
          {f && f.path !== path && <span className="faint"> → {f.path}</span>}
        </span>
        {f && <span className="faint small">{formatBytes(f.size, lang)}</span>}
        <button
          type="button"
          className="btn btn-icon"
          title={t("files.refresh")}
          aria-label={t("files.refresh")}
          disabled={file.isFetching}
          onClick={() => void file.refetch()}
        >
          <Icon name="refresh" />
        </button>
        <button type="button" className="btn" disabled={!f} onClick={() => void download(at, path, false, f?.size ?? null)}>
          <Icon name="download" />
          {t("files.download")}
        </button>
      </div>
      {f?.truncated && f.text != null && (
        <div className="banner banner-info" role="status">
          {t("files.previewCut")}
        </div>
      )}
      {err ? (
        <div className="empty" role="alert">
          <h2>{t("files.readError")}</h2>
          <p className="mono faint">{err.message}</p>
        </div>
      ) : !f ? (
        <p className="empty">{t("loading")}</p>
      ) : f.text == null ? (
        <p className="empty">{t("files.binary")}</p>
      ) : f.text === "" ? (
        <p className="empty">{t("files.emptyFile")}</p>
      ) : (
        <pre className="mono files-text" tabIndex={0} aria-label={path}>
          {f.text}
        </pre>
      )}
    </div>
  );
}

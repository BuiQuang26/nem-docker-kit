import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type {
  CommandError,
  ComposeCheck,
  ComposeFile,
  ComposeProject,
  ComposeRun,
  ServerId,
} from "../api/types";
import { byService, diffStats, lineDiff, shortPath, summarize, withContext } from "../lib/compose";
import { formatRelative } from "../lib/format";
import { onTabListKeyDown } from "../lib/tablist";
import { COMPOSE_ACTIONS, runKey, useComposeActions } from "./ComposeActions";
import { HealthPill, type Stack } from "./ComposeView";
import { ContainerStateBadge } from "./Status";

/**
 * Unsaved edits, kept for the session so opening a container and coming
 * back does not lose them. Keyed by server and path; dropped when the file
 * on the server is no longer the one the edit started from.
 */
const drafts = new Map<string, { base: string; text: string }>();
const draftKey = (serverId: ServerId, path: string) => `${serverId}|${path}`;

/** Waits until `value` has stopped changing for `ms`. */
function useDebounced<T>(value: T, ms: number): T {
  const [v, setV] = useState(value);
  useEffect(() => {
    const id = setTimeout(() => setV(value), ms);
    return () => clearTimeout(id);
  }, [value, ms]);
  return v;
}

interface Props {
  serverId: ServerId;
  serverName: string;
  production: boolean;
  stack: Stack;
  onOpenOverview: () => void;
  onBack: () => void;
  onOpenContainer: (id: string) => void;
}

export function ComposeDetailView({ serverId, serverName, production, stack, onOpenOverview, onBack, onOpenContainer }: Props) {
  const { t } = useTranslation();
  const summary = summarize(stack.containers);
  const project = stack.project;
  const actions = useComposeActions({ serverId, production });
  const busy = actions.runningAction(stack.name);

  return (
    <div className="detail">
      <nav className="crumbs" aria-label={t("detail.breadcrumb")}>
        <button type="button" className="link" onClick={onOpenOverview}>
          {serverName}
        </button>
        {production && <span className="tag-prod">{t("server.production")}</span>}
        <span aria-hidden="true">/</span>
        <button type="button" className="link" onClick={onBack}>
          {t("tabs.compose")}
        </button>
        <span aria-hidden="true">/</span>
        <span aria-current="page">{stack.name}</span>
      </nav>

      <header className="server-header detail-head">
        <div className="title">
          <div className="title-row">
            <h1 className="mono">{stack.name}</h1>
            <HealthPill summary={summary} />
          </div>
          <div className="sub mono">
            {project
              ? [project.workingDir, ...project.configFiles.map((f) => shortPath(f, project.workingDir)), ".env"].join(" · ")
              : t("compose.noDir")}
          </div>
        </div>
        {project && (
          <div className="actions">
            {COMPOSE_ACTIONS.filter((a) => a !== "up").map((a) => (
              <button
                key={a}
                type="button"
                className={a === "down" ? "btn btn-outline-danger" : "btn"}
                disabled={busy != null}
                onClick={() => actions.request(project, a)}
              >
                {busy === a ? t("actions.working") : t(`compose.verbs.${a}`)}
              </button>
            ))}
          </div>
        )}
      </header>
      <div className="banners">{actions.banners}</div>

      <div className="compose-layout">
        <ServicesPanel stack={stack} failing={summary.failing.map((c) => c.id)} onOpenContainer={onOpenContainer} />
        <div className="compose-main">
          {project ? (
            <>
              <FilesEditor
                key={project.name}
                serverId={serverId}
                project={project}
                busy={busy != null}
                onUp={() => actions.runNow(project, "up")}
                notifyOk={actions.notifyOk}
                notifyError={actions.notifyError}
              />
              <RunOutput serverId={serverId} name={stack.name} running={busy} />
            </>
          ) : (
            <div className="empty">
              <p>{t("compose.noDirHelp")}</p>
            </div>
          )}
        </div>
      </div>
      {actions.dialogs}
    </div>
  );
}

function ServicesPanel({
  stack,
  failing,
  onOpenContainer,
}: {
  stack: Stack;
  failing: string[];
  onOpenContainer: (id: string) => void;
}) {
  const { t } = useTranslation();
  const services = byService(stack.containers);
  return (
    <aside className="compose-services" aria-label={t("composeDetail.services")}>
      <h2 className="side-title">{t("composeDetail.services")}</h2>
      {services.length === 0 && <p className="faint small">{t("composeDetail.noContainers")}</p>}
      <div className="svc-cards">
        {services.map(([svc, cs]) => {
          const first = cs[0];
          const bad = cs.some((c) => failing.includes(c.id));
          return (
            <button
              key={svc}
              type="button"
              className={`svc-card${bad ? " svc-card-bad" : ""}`}
              onClick={() => onOpenContainer(first.id)}
              title={cs.map((c) => c.name).join("\n")}
            >
              <span className="svc-card-head">
                <span className="svc-name">{svc}</span>
                <ContainerStateBadge state={first.state} exitCode={first.exitCode} />
              </span>
              <span className="mono faint small">
                {first.image}
                {cs.length > 1 && ` · ${t("composeDetail.replicas", { count: cs.length })}`}
              </span>
            </button>
          );
        })}
      </div>
      <p className="side-note">{t("composeDetail.backupNote")}</p>
    </aside>
  );
}

/** Per file: what the editor shows and whether it differs from the server. */
function FilesEditor({
  serverId,
  project,
  busy,
  onUp,
  notifyOk,
  notifyError,
}: {
  serverId: ServerId;
  project: ComposeProject;
  busy: boolean;
  onUp: () => Promise<ComposeRun>;
  notifyOk: (text: string) => void;
  notifyError: (text: string) => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const filesKey = ["composeFiles", serverId, project.name];
  const files = useQuery({
    queryKey: filesKey,
    queryFn: () => api.listComposeFiles(serverId, project),
    // Saving checks the version; no need to poll the files.
    staleTime: 5 * 60_000,
    refetchOnWindowFocus: false,
  });
  const [active, setActive] = useState<string | null>(null);
  const [texts, setTexts] = useState<Record<string, string>>({});
  const [showDiff, setShowDiff] = useState(false);
  const [envShown, setEnvShown] = useState(false);
  const [conflict, setConflict] = useState<string | null>(null);

  // Restore drafts that still apply once the files are known.
  const list = files.data;
  useEffect(() => {
    if (!list) return;
    const restored: Record<string, string> = {};
    for (const f of list) {
      const d = drafts.get(draftKey(serverId, f.path));
      if (d && d.base === f.version) restored[f.path] = d.text;
      else drafts.delete(draftKey(serverId, f.path));
    }
    setTexts(restored);
  }, [list, serverId]);

  const current = list?.find((f) => f.path === active) ?? list?.[0];
  const textOf = (f: ComposeFile) => texts[f.path] ?? f.content;
  const dirtyFiles = (list ?? []).filter((f) => texts[f.path] != null && texts[f.path] !== f.content);
  const isDirty = (f: ComposeFile) => dirtyFiles.includes(f);

  const edit = (f: ComposeFile, text: string) => {
    setTexts((all) => ({ ...all, [f.path]: text }));
    if (text === f.content) drafts.delete(draftKey(serverId, f.path));
    else drafts.set(draftKey(serverId, f.path), { base: f.version, text });
  };
  const revert = (f: ComposeFile) => {
    setTexts(({ [f.path]: _, ...rest }) => rest);
    drafts.delete(draftKey(serverId, f.path));
  };

  // `docker compose config` on the edit, once typing pauses.
  const currentText = current ? textOf(current) : "";
  const settled = useDebounced(currentText, 700);
  const checking = current != null && isDirty(current);
  const check = useQuery({
    queryKey: ["composeCheck", serverId, project.name, current?.path, settled],
    queryFn: () => api.checkComposeFile(serverId, project, current!.path, settled),
    enabled: checking && settled === currentText,
    staleTime: Infinity,
    retry: false,
  });
  const checkResult: ComposeCheck | undefined = checking ? check.data : undefined;
  const checkPending = checking && (settled !== currentText || check.isFetching);

  const save = useMutation({
    mutationFn: async (targets: ComposeFile[]) => {
      const saved = [];
      for (const f of targets) {
        saved.push(
          await api.saveComposeFile(serverId, project, {
            path: f.path,
            content: textOf(f),
            baseVersion: f.version,
          }),
        );
      }
      return saved;
    },
    onSuccess: (saved) => {
      queryClient.setQueryData<ComposeFile[]>(filesKey, (old) =>
        old?.map((f) => saved.find((s) => s.file.path === f.path)?.file ?? f),
      );
      for (const s of saved) {
        drafts.delete(draftKey(serverId, s.file.path));
        notifyOk(
          s.backup
            ? t("composeDetail.savedWithBackup", {
                file: shortPath(s.file.path, project.workingDir),
                backup: shortPath(s.backup, project.workingDir),
              })
            : t("composeDetail.saved", { file: shortPath(s.file.path, project.workingDir) }),
        );
      }
      setTexts((all) => {
        const next = { ...all };
        for (const s of saved) delete next[s.file.path];
        return next;
      });
      setShowDiff(false);
    },
    onError: (e: unknown) => {
      const err = e as CommandError;
      if (err.code === "composeChanged") setConflict(err.message);
      else if (err.code !== "composeInvalid") notifyError(t("composeDetail.saveFailed", { message: err.message }));
    },
  });

  const saveAndUp = async () => {
    try {
      if (dirtyFiles.length) await save.mutateAsync(dirtyFiles);
      await onUp();
    } catch {
      // Reported by the save or run handlers.
    }
  };

  const reload = async () => {
    setConflict(null);
    for (const f of list ?? []) drafts.delete(draftKey(serverId, f.path));
    setTexts({});
    await files.refetch();
  };

  if (files.error && !list) {
    const err = files.error as unknown as CommandError;
    return (
      <section className="editor-card">
        <div className="empty" role="alert">
          <h2>{t("composeDetail.readFailed")}</h2>
          <p className="mono faint">{err.message}</p>
          <p>
            <button type="button" className="btn" onClick={() => void files.refetch()}>
              {t("errors.retry")}
            </button>
          </p>
        </div>
      </section>
    );
  }
  if (!list || !current) {
    return (
      <section className="editor-card">
        <p className="empty">{t("loading")}</p>
      </section>
    );
  }

  const invalid = save.error && (save.error as unknown as CommandError).code === "composeInvalid"
    ? (save.error as unknown as CommandError).message
    : null;
  const problem = checkResult && !checkResult.ok ? checkResult.output : invalid;
  const dirty = isDirty(current);
  const hidden = current.kind === "env" && !envShown;
  const name = (f: ComposeFile) => shortPath(f.path, project.workingDir);
  const blocked = busy || save.isPending;
  const anyInvalid = checkResult != null && !checkResult.ok;

  let status: string;
  if (!dirty) status = current.exists ? t("composeDetail.status.clean") : t("composeDetail.status.missing");
  else if (checkPending) status = t("composeDetail.status.checking");
  else if (checkResult?.ok) status = t("composeDetail.status.valid");
  else if (checkResult) status = t("composeDetail.status.invalid");
  else if (check.error) status = t("composeDetail.status.checkFailed");
  else status = t("composeDetail.status.unsaved");

  return (
    <section className="editor-card" aria-label={t("composeDetail.editorLabel", { file: name(current) })}>
      <div className="editor-bar">
        <div
          className="editor-tabs"
          role="tablist"
          onKeyDown={(e) =>
            onTabListKeyDown(
              e,
              list.map((f) => f.path),
              current.path,
              (path) => {
                setActive(path);
                setShowDiff(false);
                save.reset();
              },
            )
          }
        >
          {list.map((f) => (
            <button
              key={f.path}
              type="button"
              role="tab"
              aria-selected={f.path === current.path}
              tabIndex={f.path === current.path ? 0 : -1}
              className="editor-tab mono"
              onClick={() => {
                setActive(f.path);
                setShowDiff(false);
                save.reset();
              }}
              title={f.path}
            >
              {name(f)}
              {!f.exists && <span className="faint"> {t("composeDetail.new")}</span>}
              {isDirty(f) && (
                <span className="dirty-dot" aria-label={t("composeDetail.unsavedMark")}>
                  ●
                </span>
              )}
            </button>
          ))}
        </div>
        <span className={`editor-status${anyInvalid ? " bad" : ""}`} role="status">
          {status}
        </span>
        <div className="editor-tools">
          {dirty && (
            <>
              <button type="button" className="btn btn-sm" aria-pressed={showDiff} onClick={() => setShowDiff((v) => !v)}>
                {showDiff ? t("composeDetail.edit") : t("composeDetail.diff")}
              </button>
              <button type="button" className="btn btn-sm" onClick={() => revert(current)} disabled={blocked}>
                {t("composeDetail.revert")}
              </button>
            </>
          )}
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => save.mutate([current])}
            disabled={!dirty || blocked || anyInvalid}
          >
            {save.isPending ? t("composeDetail.saving") : t("composeDetail.save")}
          </button>
          <button
            type="button"
            className="btn btn-sm btn-primary"
            onClick={() => void saveAndUp()}
            disabled={blocked || anyInvalid}
            title={t("composeDetail.saveUpHelp")}
          >
            {dirtyFiles.length ? t("composeDetail.saveUp") : t("compose.verbs.up")}
          </button>
        </div>
      </div>

      {conflict && (
        <div className="banner banner-danger editor-banner" role="alert">
          <span>{t("composeDetail.conflict", { file: name(current) })}</span>
          <button type="button" className="btn btn-banner" onClick={() => void reload()}>
            {t("composeDetail.reload")}
          </button>
          <button type="button" className="btn btn-banner" onClick={() => setConflict(null)}>
            {t("actions.dismiss")}
          </button>
        </div>
      )}

      {hidden ? (
        <div className="env-guard">
          <p>{t("composeDetail.envHidden")}</p>
          <button type="button" className="btn" onClick={() => setEnvShown(true)}>
            {current.exists ? t("composeDetail.envShow") : t("composeDetail.envCreate")}
          </button>
        </div>
      ) : showDiff ? (
        <DiffView before={current.content} after={textOf(current)} />
      ) : (
        <CodeEditor
          key={current.path}
          value={textOf(current)}
          label={name(current)}
          readOnly={blocked}
          onChange={(text) => edit(current, text)}
          onSave={() => dirty && !anyInvalid && !blocked && save.mutate([current])}
        />
      )}

      {problem && !hidden && (
        <pre className="editor-problem" role="alert">
          {problem}
        </pre>
      )}
      {dirtyFiles.length > 1 && (
        <p className="editor-foot faint small">
          {t("composeDetail.otherDirty", { files: dirtyFiles.map(name).join(", ") })}
        </p>
      )}
    </section>
  );
}

/** Text area with line numbers; Tab inserts spaces (YAML forbids tabs). */
function CodeEditor({
  value,
  label,
  readOnly,
  onChange,
  onSave,
}: {
  value: string;
  label: string;
  readOnly: boolean;
  onChange: (text: string) => void;
  onSave: () => void;
}) {
  const gutter = useRef<HTMLPreElement>(null);
  const lines = value.split("\n").length;
  return (
    <div className="code-editor">
      <pre ref={gutter} className="gutter" aria-hidden="true">
        {Array.from({ length: lines }, (_, i) => i + 1).join("\n")}
      </pre>
      <textarea
        aria-label={label}
        value={value}
        readOnly={readOnly}
        spellCheck={false}
        autoCapitalize="off"
        autoCorrect="off"
        wrap="off"
        onChange={(e) => onChange(e.target.value)}
        onScroll={(e) => {
          if (gutter.current) gutter.current.scrollTop = e.currentTarget.scrollTop;
        }}
        onKeyDown={(e) => {
          if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") {
            e.preventDefault();
            onSave();
          } else if (e.key === "Tab" && !e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey) {
            e.preventDefault();
            const el = e.currentTarget;
            const { selectionStart: a, selectionEnd: b } = el;
            onChange(el.value.slice(0, a) + "  " + el.value.slice(b));
            requestAnimationFrame(() => el.setSelectionRange(a + 2, a + 2));
          }
        }}
      />
    </div>
  );
}

function DiffView({ before, after }: { before: string; after: string }) {
  const { t } = useTranslation();
  const diff = lineDiff(before, after);
  const { added, removed } = diffStats(diff);
  return (
    <div className="diff-view">
      <p className="diff-stats small">
        <span className="diff-add-text">+{added}</span> <span className="diff-del-text">−{removed}</span>{" "}
        <span className="faint">{t("composeDetail.diffNote")}</span>
      </p>
      <div className="diff-lines mono" role="table" aria-label={t("composeDetail.diff")}>
        {withContext(diff).map((d, i) =>
          d.kind === "skip" ? (
            <div key={i} className="diff-skip" role="row">
              <span role="cell">{t("composeDetail.diffSkip", { count: d.count })}</span>
            </div>
          ) : (
            <div key={i} className={`diff-line diff-${d.kind}`} role="row">
              <span className="diff-no" role="cell">{d.oldNo ?? ""}</span>
              <span className="diff-no" role="cell">{d.newNo ?? ""}</span>
              <span className="diff-sign" role="cell" aria-label={t(`composeDetail.diffKind.${d.kind}`)}>
                {d.kind === "add" ? "+" : d.kind === "del" ? "−" : " "}
              </span>
              <span className="diff-text" role="cell">{d.text || " "}</span>
            </div>
          ),
        )}
      </div>
    </div>
  );
}

function RunOutput({ serverId, name, running }: { serverId: ServerId; name: string; running: string | null }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  // Filled by useComposeActions; nothing to fetch.
  const last = useQuery<ComposeRun | null>({
    queryKey: runKey(serverId, name),
    queryFn: () => null,
    enabled: false,
    staleTime: Infinity,
  }).data;

  return (
    <section className="run-card" aria-label={t("composeDetail.output")} aria-live="polite">
      <div className="run-head">
        <span className="mono">
          $ {running ? t(`compose.commands.${running}`) : (last?.command ?? "docker compose …")}
        </span>
        <span className="run-meta">
          {running ? (
            <>
              <span className="spinner" aria-hidden="true" /> {t("composeDetail.runningNow")}
            </>
          ) : last ? (
            <>
              <span className={last.ok ? "ok-text" : "danger-text"}>
                {last.ok ? t("composeDetail.runOk") : t("composeDetail.runFailed", { code: last.exitCode ?? "?" })}
              </span>
              {" · "}
              {t("composeDetail.ranAgo", {
                ago: formatRelative(last.finishedAt, lang),
                secs: (last.durationMs / 1000).toFixed(1),
              })}
            </>
          ) : null}
        </span>
      </div>
      {last && !running ? (
        <pre className="run-output">
          {last.truncated && <span className="faint">{t("composeDetail.truncated")}{"\n"}</span>}
          {last.output.trimEnd() || t("composeDetail.noOutput")}
        </pre>
      ) : (
        <p className="run-empty faint small">{running ? t("composeDetail.waiting") : t("composeDetail.noRun")}</p>
      )}
    </section>
  );
}

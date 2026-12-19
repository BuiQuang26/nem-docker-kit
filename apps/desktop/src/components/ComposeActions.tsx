import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, ComposeAction, ComposeProject, ComposeRun, ServerId } from "../api/types";
import { useModal } from "./VolumeActions";

interface Notice {
  id: number;
  kind: "ok" | "danger";
  text: string;
  /** Project whose output the notice is about (opens its page). */
  project?: ComposeProject;
}

/** Order of the buttons wherever a stack's actions are listed. */
export const COMPOSE_ACTIONS: ComposeAction[] = ["up", "pull", "restart", "stop", "down"];

/** Actions that interrupt the service, and so ask first on production. */
const INTERRUPTS: ReadonlySet<ComposeAction> = new Set(["restart", "stop"]);

/** Last run of each project, kept in the query cache for this session. */
export const runKey = (serverId: ServerId, project: string) => ["composeRun", serverId, project];

/**
 * `docker compose` runs on one server, with their confirmation dialogs and
 * result banners. `down` always asks (it removes containers); `restart`
 * and `stop` ask on production servers.
 */
export function useComposeActions({
  serverId,
  production,
  onOpenOutput,
}: {
  serverId: ServerId;
  production: boolean;
  /** Shown as a link on a failed run's banner. */
  onOpenOutput?: (project: ComposeProject) => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [notices, setNotices] = useState<Notice[]>([]);
  const [asking, setAsking] = useState<{ project: ComposeProject; action: ComposeAction } | null>(null);
  const [running, setRunning] = useState<Map<string, ComposeAction>>(new Map());

  // A new result about a project replaces the older one about it.
  const notify = (n: Omit<Notice, "id">) =>
    setNotices((all) => [
      ...all.filter((x) => !n.project || x.project?.name !== n.project.name).slice(-3),
      { ...n, id: Date.now() + Math.random() },
    ]);

  const refresh = () => {
    for (const key of ["containers", "container", "volumes", "networks", "network", "overview", "servers"]) {
      void queryClient.invalidateQueries({ queryKey: [key, serverId] });
    }
    void queryClient.invalidateQueries({ queryKey: ["servers"] });
  };

  const run = useMutation({
    mutationFn: ({ project, action }: { project: ComposeProject; action: ComposeAction }) =>
      api.runCompose(serverId, project, action),
    onMutate: ({ project, action }) => setRunning((m) => new Map(m).set(project.name, action)),
    onSuccess: (r: ComposeRun, { project }) => {
      queryClient.setQueryData(runKey(serverId, project.name), r);
      notify(
        r.ok
          ? { kind: "ok", project, text: t("compose.ranOk", { command: r.command, name: project.name }) }
          : {
              kind: "danger",
              project,
              text: t("compose.ranFailed", {
                command: r.command,
                name: project.name,
                code: r.exitCode ?? "?",
              }),
            },
      );
    },
    onError: (e: unknown, { project }) =>
      notify({
        kind: "danger",
        text: t("compose.runError", { name: project.name, message: (e as CommandError).message }),
      }),
    onSettled: (_r, _e, { project }) => {
      setRunning((m) => {
        const next = new Map(m);
        next.delete(project.name);
        return next;
      });
      refresh();
    },
  });

  const request = (project: ComposeProject, action: ComposeAction) => {
    if (action === "down" || (production && INTERRUPTS.has(action))) setAsking({ project, action });
    else run.mutate({ project, action });
  };

  const banners = (
    <>
      {[...running].map(([name, action]) => (
        <div key={`run-${name}`} className="banner banner-info" role="status">
          <span className="spinner" aria-hidden="true" />
          {t("compose.running", { command: t(`compose.commands.${action}`), name })}
        </div>
      ))}
      {notices.map((n) => (
        <div key={n.id} className={`banner banner-${n.kind}`} role={n.kind === "danger" ? "alert" : "status"}>
          <span>{n.text}</span>
          {n.kind === "danger" && n.project && onOpenOutput && (
            <button type="button" className="btn btn-banner" onClick={() => onOpenOutput(n.project!)}>
              {t("compose.seeOutput")}
            </button>
          )}
          <button
            type="button"
            className="btn btn-banner"
            onClick={() => setNotices((all) => all.filter((x) => x.id !== n.id))}
          >
            {t("actions.dismiss")}
          </button>
        </div>
      ))}
    </>
  );

  const dialogs = asking && (
    <ConfirmDialog
      key={`${asking.project.name}-${asking.action}`}
      project={asking.project}
      action={asking.action}
      production={production}
      onCancel={() => setAsking(null)}
      onConfirm={() => {
        run.mutate(asking);
        setAsking(null);
      }}
    />
  );

  return {
    request,
    /** Runs without asking (the caller already did, e.g. "Save & up"). */
    runNow: (project: ComposeProject, action: ComposeAction) => run.mutateAsync({ project, action }),
    runningAction: (name: string) => running.get(name) ?? null,
    banners,
    dialogs,
    notifyError: (text: string) => notify({ kind: "danger", text }),
    notifyOk: (text: string) => notify({ kind: "ok", text }),
  };
}

function ConfirmDialog({
  project,
  action,
  production,
  onCancel,
  onConfirm,
}: {
  project: ComposeProject;
  action: ComposeAction;
  production: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const { t } = useTranslation();
  const uid = useId();
  const ref = useModal();
  const danger = action === "down" || action === "stop";
  return (
    <dialog
      ref={ref}
      className="dialog dialog-sm"
      aria-labelledby={`${uid}-title`}
      onCancel={(e) => {
        e.preventDefault();
        onCancel();
      }}
    >
      <form
        method="dialog"
        onSubmit={(e) => {
          e.preventDefault();
          onConfirm();
        }}
      >
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{t(`compose.confirmTitle.${action}`, { name: project.name })}</h1>
        </header>
        <div className="dialog-body">
          {production && <p className="warn-text">{t("actions.productionWarning")}</p>}
          <p>{t(`compose.confirmBody.${action}`)}</p>
          <p className="mono faint small">
            $ cd {project.workingDir} && {t(`compose.commands.${action}`)}
          </p>
        </div>
        <footer className="dialog-foot">
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel} autoFocus>
            {t("actions.cancel")}
          </button>
          <button type="submit" className={`btn btn-lg ${danger ? "btn-danger" : "btn-primary"}`}>
            {t(`compose.verbs.${action}`)}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

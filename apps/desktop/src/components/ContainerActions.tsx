import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, ContainerAction, ContainerState, ServerId } from "../api/types";
import { ModalDialog } from "./Modal";
import { RowMenu } from "./RowMenu";

export type Verb = ContainerAction | "remove";

/** What an action needs to know about a container. */
export interface Target {
  id: string;
  name: string;
  state: ContainerState;
}

/** Actions that make sense for a container in `state`, in menu order. */
export function verbsFor(state: ContainerState): Verb[] {
  switch (state) {
    case "running":
      return ["restart", "stop", "pause", "kill", "remove"];
    case "paused":
      return ["unpause", "stop", "kill", "remove"];
    case "restarting":
      return ["stop", "kill", "remove"];
    case "removing":
      return [];
    default:
      return ["start", "remove"];
  }
}

const DESTRUCTIVE: Verb[] = ["stop", "restart", "kill"];

interface Pending {
  verb: Verb;
  targets: Target[];
}

export interface Failure {
  name: string;
  error: CommandError;
}

/**
 * Runs container actions one after another (they share one connection to
 * the daemon anyway) and asks first when an action removes something, or
 * interrupts a container on a production server.
 */
export function useContainerActions(
  serverId: ServerId,
  production: boolean,
  onDone?: (verb: Verb, failed: Failure[]) => void,
) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [pending, setPending] = useState<Pending | null>(null);
  const [failures, setFailures] = useState<Failure[]>([]);
  const [busy, setBusy] = useState<Set<string>>(new Set());

  const run = useMutation({
    mutationFn: async ({ verb, targets, force, volumes }: Pending & { force: boolean; volumes: boolean }) => {
      const failed: Failure[] = [];
      for (const c of targets) {
        try {
          if (verb === "remove") await api.removeContainer(serverId, c.id, force, volumes);
          else await api.containerAction(serverId, c.id, verb);
        } catch (e) {
          failed.push({ name: c.name, error: e as CommandError });
        }
      }
      return failed;
    },
    onMutate: ({ targets }) => {
      setFailures([]);
      setBusy(new Set(targets.map((c) => c.id)));
    },
    onSuccess: (failed, { verb }) => {
      setFailures(failed);
      onDone?.(verb, failed);
    },
    onSettled: () => {
      setBusy(new Set());
      void queryClient.invalidateQueries({ queryKey: ["containers", serverId] });
      void queryClient.invalidateQueries({ queryKey: ["container", serverId] });
      void queryClient.invalidateQueries({ queryKey: ["overview", serverId] });
      void queryClient.invalidateQueries({ queryKey: ["servers"] });
      // Removing a container frees its volumes (and may delete anonymous ones).
      void queryClient.invalidateQueries({ queryKey: ["volumes", serverId] });
      void queryClient.invalidateQueries({ queryKey: ["volumeUsage", serverId] });
      // Starting or stopping changes who holds a network.
      void queryClient.invalidateQueries({ queryKey: ["network", serverId] });
    },
  });

  const request = (verb: Verb, targets: Target[]) => {
    if (targets.length === 0) return;
    if (verb === "remove" || (production && DESTRUCTIVE.includes(verb))) {
      setPending({ verb, targets });
    } else {
      run.mutate({ verb, targets, force: false, volumes: false });
    }
  };

  const dialog = pending && (
    <ConfirmDialog
      pending={pending}
      production={production}
      onCancel={() => setPending(null)}
      onConfirm={(force, volumes) => {
        run.mutate({ ...pending, force, volumes });
        setPending(null);
      }}
    />
  );

  const failureBanner = failures.length > 0 && (
    <div className="banner banner-danger" role="alert">
      <span>
        {failures.length === 1
          ? t("actions.failedOne", { name: failures[0].name, message: failures[0].error.message })
          : t("actions.failedMany", {
              count: failures.length,
              names: failures.map((f) => f.name).join(", "),
              message: failures[0].error.message,
            })}
      </span>
      <button type="button" className="btn btn-banner" onClick={() => setFailures([])}>
        {t("actions.dismiss")}
      </button>
    </div>
  );

  return { request, busy, running: run.isPending, dialog, failureBanner };
}

function ConfirmDialog({
  pending,
  production,
  onCancel,
  onConfirm,
}: {
  pending: Pending;
  production: boolean;
  onCancel: () => void;
  onConfirm: (force: boolean, volumes: boolean) => void;
}) {
  const { t } = useTranslation();
  const { verb, targets } = pending;
  const remove = verb === "remove";
  const runningCount = targets.filter((c) => c.state === "running" || c.state === "restarting" || c.state === "paused").length;
  const [force, setForce] = useState(false);
  const [volumes, setVolumes] = useState(false);

  const names = targets.length === 1 ? targets[0].name : t("actions.nContainers", { count: targets.length });

  return (
    <ModalDialog
      title={t(`actions.confirmTitle.${verb}`, { name: names })}
      onClose={onCancel}
      onSubmit={(e) => {
        e.preventDefault();
        onConfirm(force, volumes);
      }}
      footer={
        <>
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel}>
            {t("actions.cancel")}
          </button>
          <button
            type="submit"
            className="btn btn-lg btn-danger"
            disabled={remove && runningCount === targets.length && !force}
            autoFocus
          >
            {t(`actions.verbs.${verb}`)}
          </button>
        </>
      }
    >
      {production && <p className="warn-text">{t("actions.productionWarning")}</p>}
      {/* Vietnamese has no singular plural form: one key per case. */}
      <p>{t(`actions.${targets.length > 1 ? "confirmBodyMany" : "confirmBody"}.${verb}`)}</p>
      {targets.length > 1 && (
        <ul className="confirm-list mono">
          {targets.slice(0, 8).map((c) => (
            <li key={c.id}>{c.name}</li>
          ))}
          {targets.length > 8 && <li className="faint">{t("actions.andMore", { count: targets.length - 8 })}</li>}
        </ul>
      )}
      {remove && (
        <div className="checks-col">
          {runningCount > 0 && (
            <label className="check">
              <input type="checkbox" checked={force} onChange={(e) => setForce(e.target.checked)} />
              {t("actions.force", { count: runningCount })}
            </label>
          )}
          <label className="check">
            <input type="checkbox" checked={volumes} onChange={(e) => setVolumes(e.target.checked)} />
            {t("actions.removeVolumes")}
          </label>
        </div>
      )}
    </ModalDialog>
  );
}

/** The "⋯" menu of one container. */
export function ActionMenu({
  target,
  disabled,
  onAction,
  onOpen,
  onExec,
  onExecWith,
  terminalsFull,
  label,
}: {
  target: Target;
  disabled?: boolean;
  onAction: (verb: Verb) => void;
  /** Adds "Details" at the top of the menu. */
  onOpen?: () => void;
  /** Adds "Open terminal" for a running container. */
  onExec?: () => void;
  /** Adds "Open terminal with…" (shell and user) for a running container. */
  onExecWith?: () => void;
  /** No room for another terminal on this server. */
  terminalsFull?: boolean;
  label: string;
}) {
  const { t } = useTranslation();
  const items = [
    ...(onOpen ? [{ label: t("actions.details"), onClick: onOpen }] : []),
    ...(target.state === "running"
      ? [
          { label: t("detail.exec"), onClick: onExec },
          { label: t("exec.openWith"), onClick: onExecWith },
        ].flatMap(({ label, onClick }) =>
          onClick
            ? [
                {
                  label,
                  onClick,
                  disabled: terminalsFull,
                  title: terminalsFull ? t("errors.terminalLimit") : undefined,
                },
              ]
            : [],
        )
      : []),
    ...verbsFor(target.state).map((v) => ({
      label: t(`actions.verbs.${v}`),
      danger: v === "remove" || v === "kill",
      onClick: () => onAction(v),
    })),
  ];
  return <RowMenu label={label} items={items} disabled={disabled} />;
}

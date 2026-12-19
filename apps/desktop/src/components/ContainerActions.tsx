import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, ContainerAction, ContainerState, ServerId } from "../api/types";
import { Icon } from "./Icon";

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
  const uid = useId();
  const ref = useRef<HTMLDialogElement>(null);
  const { verb, targets } = pending;
  const remove = verb === "remove";
  const runningCount = targets.filter((c) => c.state === "running" || c.state === "restarting" || c.state === "paused").length;
  const [force, setForce] = useState(false);
  const [volumes, setVolumes] = useState(false);

  useEffect(() => {
    const dlg = ref.current;
    if (dlg && !dlg.open) dlg.showModal();
  }, []);

  const names = targets.length === 1 ? targets[0].name : t("actions.nContainers", { count: targets.length });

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
          onConfirm(force, volumes);
        }}
      >
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{t(`actions.confirmTitle.${verb}`, { name: names })}</h1>
        </header>
        <div className="dialog-body">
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
        </div>
        <footer className="dialog-foot">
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
        </footer>
      </form>
    </dialog>
  );
}

/** The "⋯" menu of one container. */
export function ActionMenu({
  target,
  disabled,
  onAction,
  onOpen,
  label,
}: {
  target: Target;
  disabled?: boolean;
  onAction: (verb: Verb) => void;
  /** Adds "Details" at the top of the menu. */
  onOpen?: () => void;
  label: string;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  /** Fixed position: the menu must not be clipped by a scrolling table. */
  const [pos, setPos] = useState<React.CSSProperties>({});
  const wrap = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);

  const toggle = () => {
    if (open) {
      setOpen(false);
      return;
    }
    const r = button.current!.getBoundingClientRect();
    const right = window.innerWidth - r.right;
    const room = window.innerHeight - r.bottom;
    // About 36px per item: open upwards when it would not fit below.
    const needed = (verbsFor(target.state).length + (onOpen ? 1 : 0)) * 36 + 16;
    setPos(
      room < needed && r.top > room
        ? { position: "fixed", right, bottom: window.innerHeight - r.top + 6, top: "auto" }
        : { position: "fixed", right, top: r.bottom + 6 },
    );
    setOpen(true);
  };

  useEffect(() => {
    if (!open) return;
    const close = (e: Event) => {
      if (!wrap.current?.contains(e.target as Node)) setOpen(false);
    };
    const dismiss = () => setOpen(false);
    // A fixed menu would drift away from its button: close when something
    // around the button scrolls (not, say, a log panel elsewhere).
    const onScroll = (e: Event) => {
      const t = e.target;
      if (t === document || (t instanceof Node && t.contains(button.current))) setOpen(false);
    };
    document.addEventListener("mousedown", close);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", dismiss);
    // Focus the first item so the menu works from the keyboard.
    wrap.current?.querySelector<HTMLButtonElement>('[role="menuitem"]')?.focus();
    return () => {
      document.removeEventListener("mousedown", close);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", dismiss);
    };
  }, [open]);

  const verbs = verbsFor(target.state);

  return (
    <div
      className="menu-wrap"
      ref={wrap}
      onKeyDown={(e) => {
        if (e.key === "Escape" && open) {
          e.stopPropagation();
          setOpen(false);
        }
        if (open && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
          e.preventDefault();
          const items = [...(wrap.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]') ?? [])];
          const i = items.indexOf(document.activeElement as HTMLButtonElement);
          const next = e.key === "ArrowDown" ? (i + 1) % items.length : (i - 1 + items.length) % items.length;
          items[next]?.focus();
        }
      }}
    >
      <button
        ref={button}
        type="button"
        className="btn btn-icon"
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        disabled={disabled}
        onClick={toggle}
      >
        <Icon name="more" size={16} />
      </button>
      {open && (
        <div className="popover menu" role="menu" style={pos}>
          {onOpen && (
            <button
              type="button"
              role="menuitem"
              onClick={() => {
                setOpen(false);
                onOpen();
              }}
            >
              {t("actions.details")}
            </button>
          )}
          {verbs.map((v) => (
            <button
              key={v}
              type="button"
              role="menuitem"
              className={v === "remove" || v === "kill" ? "danger-item" : undefined}
              onClick={() => {
                setOpen(false);
                onAction(v);
              }}
            >
              {t(`actions.verbs.${v}`)}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

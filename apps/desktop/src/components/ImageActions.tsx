import { useMutation, useMutationState, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type {
  CommandError,
  ContainerSummary,
  ImageSummary,
  ImagesRemoved,
  PullResult,
  ServerId,
} from "../api/types";
import { formatBytes } from "../lib/format";
import { isDangling, isValidImageRef, shortImageId, withDefaultTag } from "../lib/images";

/** What removing needs to know about one row. */
export interface ImageTarget {
  /** Tag, or image id for an untagged image. */
  ref: string;
  /** Shown in dialogs and messages. */
  label: string;
  imageId: string;
}

const BUSY_STATES = new Set(["running", "restarting", "paused"]);

/** Containers per image id, and how many of them keep it busy. */
export function usersByImage(containers: ContainerSummary[] | undefined) {
  const map = new Map<string, { all: ContainerSummary[]; busy: number }>();
  for (const c of containers ?? []) {
    const entry = map.get(c.imageId) ?? { all: [], busy: 0 };
    entry.all.push(c);
    if (BUSY_STATES.has(c.state)) entry.busy++;
    map.set(c.imageId, entry);
  }
  return map;
}

interface Notice {
  id: number;
  kind: "ok" | "danger";
  text: string;
}

/**
 * Pull, remove and prune for one server, with their dialogs and result
 * banners. Pulls live in the query client's mutation cache, so one keeps
 * going (and stays listed) when the user leaves the screen meanwhile.
 */
export function useImageActions({
  serverId,
  production,
  images,
  containers,
  onRemoved,
}: {
  serverId: ServerId;
  production: boolean;
  images: ImageSummary[] | undefined;
  containers: ContainerSummary[] | undefined;
  onRemoved?: (failed: number) => void;
}) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const queryClient = useQueryClient();
  const [notices, setNotices] = useState<Notice[]>([]);
  const [pullOpen, setPullOpen] = useState<string | null>(null);
  const [pruneOpen, setPruneOpen] = useState(false);
  const [removing, setRemoving] = useState<ImageTarget[] | null>(null);
  const [busy, setBusy] = useState<Set<string>>(new Set());

  const notify = (kind: Notice["kind"], text: string) =>
    setNotices((n) => [...n.slice(-2), { id: Date.now() + Math.random(), kind, text }]);

  const refresh = () => {
    for (const key of ["images", "image", "diskUsage", "overview", "events"]) {
      void queryClient.invalidateQueries({ queryKey: [key, serverId] });
    }
    void queryClient.invalidateQueries({ queryKey: ["servers"] });
  };

  const pullKey = ["pullImage", serverId];
  const pull = useMutation({
    mutationKey: pullKey,
    mutationFn: (reference: string) => api.pullImage(serverId, reference),
    // Runs even when the screen was left meanwhile (unlike mutate() callbacks).
    onSettled: refresh,
  });
  const pulls = useMutationState({
    filters: { mutationKey: pullKey },
    select: (m) => ({
      id: m.mutationId,
      status: m.state.status,
      reference: m.state.variables as string,
      data: m.state.data as PullResult | undefined,
      error: m.state.error as unknown as CommandError | null,
    }),
  });
  const dismissPull = (id: number) => {
    const cache = queryClient.getMutationCache();
    const m = cache.getAll().find((x) => x.mutationId === id);
    if (m) cache.remove(m);
  };

  const remove = useMutation({
    mutationFn: async ({ targets, force }: { targets: ImageTarget[]; force: boolean }) => {
      const done: { target: ImageTarget; result: ImagesRemoved }[] = [];
      const failed: { target: ImageTarget; error: CommandError }[] = [];
      // One after another: the daemon serialises image deletes anyway.
      for (const target of targets) {
        try {
          done.push({ target, result: await api.removeImage(serverId, target.ref, force) });
        } catch (e) {
          failed.push({ target, error: e as CommandError });
        }
      }
      return { done, failed };
    },
    onMutate: ({ targets }) => setBusy(new Set(targets.map((x) => x.ref))),
    onSuccess: ({ done, failed }) => {
      if (done.length === 1) {
        const { target, result } = done[0];
        notify(
          "ok",
          result.deleted.length > 0
            ? t("images.removedOne", { name: target.label })
            : t("images.untaggedOne", { name: target.label }),
        );
      } else if (done.length > 1) {
        notify("ok", t("images.removedMany", { count: done.length }));
      }
      if (failed.length === 1) {
        notify("danger", t("images.failedOne", { name: failed[0].target.label, message: failed[0].error.message }));
      } else if (failed.length > 1) {
        notify(
          "danger",
          t("images.failedMany", {
            count: failed.length,
            names: failed.map((f) => f.target.label).join(", "),
            message: failed[0].error.message,
          }),
        );
      }
      onRemoved?.(failed.length);
    },
    onSettled: () => {
      setBusy(new Set());
      refresh();
    },
  });

  const prune = useMutation({
    mutationFn: (all: boolean) => api.pruneImages(serverId, all),
    onSuccess: (r) =>
      notify(
        "ok",
        r.deleted.length === 0
          ? t("images.pruneNothing")
          : t("images.pruned", { size: formatBytes(r.spaceReclaimed, lang) }),
      ),
    onError: (e) => notify("danger", t("images.pruneFailed", { message: (e as unknown as CommandError).message })),
    onSettled: refresh,
  });

  const users = usersByImage(containers);

  const dialogs = (
    <>
      {pullOpen != null && (
        <PullDialog
          initial={pullOpen}
          onCancel={() => setPullOpen(null)}
          onPull={(ref) => {
            setPullOpen(null);
            pull.mutate(ref);
          }}
        />
      )}
      {removing && (
        <RemoveDialog
          targets={removing}
          production={production}
          users={users}
          onCancel={() => setRemoving(null)}
          onConfirm={(force) => {
            remove.mutate({ targets: removing, force });
            setRemoving(null);
          }}
        />
      )}
      {pruneOpen && images && (
        <PruneDialog
          images={images}
          users={users}
          production={production}
          onCancel={() => setPruneOpen(false)}
          onConfirm={(all) => {
            setPruneOpen(false);
            prune.mutate(all);
          }}
        />
      )}
    </>
  );

  const banners = (
    <>
      {pulls.map((p) => (
        <div
          key={p.id}
          className={`banner ${p.status === "error" ? "banner-danger" : p.status === "success" ? "banner-ok" : "banner-info"}`}
          role={p.status === "error" ? "alert" : "status"}
        >
          <span>
            {p.status === "pending"
              ? t("images.pulling", { ref: withDefaultTag(p.reference) })
              : p.status === "error"
                ? t("images.pullFailed", { ref: withDefaultTag(p.reference), message: p.error?.message })
                : p.data?.upToDate
                  ? t("images.upToDate", { ref: p.data.reference })
                  : t("images.pulled", { ref: p.data?.reference ?? p.reference })}
          </span>
          {p.status !== "pending" && (
            <button type="button" className="btn btn-banner" onClick={() => dismissPull(p.id)}>
              {t("actions.dismiss")}
            </button>
          )}
        </div>
      ))}
      {prune.isPending && (
        <div className="banner banner-info" role="status">
          {t("images.pruning")}
        </div>
      )}
      {notices.map((n) => (
        <div key={n.id} className={`banner banner-${n.kind}`} role={n.kind === "danger" ? "alert" : "status"}>
          <span>{n.text}</span>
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

  return {
    openPull: (initial = "") => setPullOpen(initial),
    /** Pull again what a tag names (fetch a newer build of it). */
    repull: (ref: string) => pull.mutate(ref),
    openPrune: () => setPruneOpen(true),
    requestRemove: (targets: ImageTarget[]) => targets.length > 0 && setRemoving(targets),
    pulling: pulls.some((p) => p.status === "pending"),
    pruning: prune.isPending,
    removing: remove.isPending,
    busy,
    users,
    dialogs,
    banners,
  };
}

function useModal() {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dlg = ref.current;
    if (dlg && !dlg.open) dlg.showModal();
  }, []);
  return ref;
}

function PullDialog({
  initial,
  onCancel,
  onPull,
}: {
  initial: string;
  onCancel: () => void;
  onPull: (ref: string) => void;
}) {
  const { t } = useTranslation();
  const uid = useId();
  const ref = useModal();
  const [value, setValue] = useState(initial);
  const [touched, setTouched] = useState(false);
  const trimmed = value.trim();
  const valid = isValidImageRef(trimmed);
  const showError = touched && trimmed !== "" && !valid;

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
          setTouched(true);
          if (valid) onPull(trimmed);
        }}
      >
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{t("images.pullTitle")}</h1>
        </header>
        <div className="dialog-body">
          <label className="field">
            <span>{t("images.pullLabel")}</span>
            <input
              className="mono"
              value={value}
              onChange={(e) => setValue(e.target.value)}
              onBlur={() => setTouched(true)}
              placeholder={t("images.pullPlaceholder")}
              spellCheck={false}
              autoCapitalize="off"
              autoComplete="off"
              autoFocus
              aria-invalid={showError || undefined}
              aria-describedby={`${uid}-help`}
            />
            {showError && (
              <span className="field-error" role="alert">
                {t("images.pullInvalid")}
              </span>
            )}
          </label>
          <p id={`${uid}-help`} className="faint small">
            {valid && !trimmed.includes(":") && !trimmed.includes("@")
              ? t("images.pullWillTag", { ref: withDefaultTag(trimmed) })
              : t("images.pullHelp")}
          </p>
        </div>
        <footer className="dialog-foot">
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel}>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-primary" disabled={!valid}>
            {t("images.pullSubmit")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

function RemoveDialog({
  targets,
  production,
  users,
  onCancel,
  onConfirm,
}: {
  targets: ImageTarget[];
  production: boolean;
  users: ReturnType<typeof usersByImage>;
  onCancel: () => void;
  onConfirm: (force: boolean) => void;
}) {
  const { t } = useTranslation();
  const uid = useId();
  const ref = useModal();
  const [force, setForce] = useState(false);
  const busy = targets.filter((x) => (users.get(x.imageId)?.busy ?? 0) > 0);
  const stopped = targets.filter(
    (x) => (users.get(x.imageId)?.all.length ?? 0) > 0 && (users.get(x.imageId)?.busy ?? 0) === 0,
  );
  const many = targets.length > 1;
  const name = many ? t("images.nImages", { count: targets.length }) : targets[0].label;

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
          onConfirm(force);
        }}
      >
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{t("images.removeTitle", { name })}</h1>
        </header>
        <div className="dialog-body">
          {production && <p className="warn-text">{t("actions.productionWarning")}</p>}
          <p>{t(many ? "images.removeBodyMany" : "images.removeBody")}</p>
          {many && (
            <ul className="confirm-list mono">
              {targets.slice(0, 8).map((x) => (
                <li key={x.ref}>{x.label}</li>
              ))}
              {targets.length > 8 && (
                <li className="faint">{t("images.andMore", { count: targets.length - 8 })}</li>
              )}
            </ul>
          )}
          {busy.length > 0 && (
            <p className="warn-text">
              {many
                ? t("images.inUseRunningMany", { count: busy.length })
                : t("images.inUseRunning")}
            </p>
          )}
          {stopped.length > 0 && (
            <div className="checks-col">
              <label className="check">
                <input type="checkbox" checked={force} onChange={(e) => setForce(e.target.checked)} />
                {t("images.force", { count: stopped.length })}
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
            disabled={busy.length === targets.length}
            autoFocus
          >
            {t("actions.verbs.remove")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

function PruneDialog({
  images,
  users,
  production,
  onCancel,
  onConfirm,
}: {
  images: ImageSummary[];
  users: ReturnType<typeof usersByImage>;
  production: boolean;
  onCancel: () => void;
  onConfirm: (all: boolean) => void;
}) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const uid = useId();
  const ref = useModal();
  const [all, setAll] = useState(false);
  const unused = images.filter((i) => (i.containers ?? users.get(i.id)?.all.length ?? 0) === 0);
  const picked = all ? unused : unused.filter(isDangling);
  const size = picked.reduce((n, i) => n + i.size, 0);
  const option = (value: boolean, label: string, list: ImageSummary[]) => (
    <label className="radio">
      <input type="radio" name={`${uid}-mode`} checked={all === value} onChange={() => setAll(value)} />
      <span>
        {label}{" "}
        <span className="faint">
          · {t("images.pruneCount", { count: list.length })}
        </span>
      </span>
    </label>
  );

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
          onConfirm(all);
        }}
      >
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{t("images.pruneTitle")}</h1>
        </header>
        <div className="dialog-body">
          {production && <p className="warn-text">{t("actions.productionWarning")}</p>}
          <fieldset className="auth">
            <legend className="sr-only">{t("images.pruneMode")}</legend>
            {option(false, t("images.pruneDangling"), unused.filter(isDangling))}
            {option(true, t("images.pruneAll"), unused)}
          </fieldset>
          {all && unused.some((i) => !isDangling(i)) && <p className="warn-text">{t("images.pruneAllWarn")}</p>}
          <p>
            {picked.length === 0
              ? t("images.pruneNothing")
              : t("images.pruneEstimate", { count: picked.length, size: formatBytes(size, lang) })}
          </p>
          {picked.length > 0 && (
            <ul className="confirm-list mono">
              {picked.slice(0, 8).map((i) => (
                <li key={i.id}>{isDangling(i) ? `<none> ${shortImageId(i.id)}` : i.tags.join(", ")}</li>
              ))}
              {picked.length > 8 && (
                <li className="faint">{t("images.andMore", { count: picked.length - 8 })}</li>
              )}
            </ul>
          )}
          <p className="faint small">{t("images.pruneNote")}</p>
        </div>
        <footer className="dialog-foot">
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel}>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-danger" disabled={picked.length === 0} autoFocus>
            {t("images.pruneSubmit")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

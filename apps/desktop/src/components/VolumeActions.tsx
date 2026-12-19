import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type {
  CommandError,
  ContainerSummary,
  ServerId,
  VolumeCreate,
  VolumeSummary,
  VolumeUsage,
} from "../api/types";
import { formatBytes } from "../lib/format";
import { isValidVolumeName, parseKeyValues, shortVolumeName, usersByVolume } from "../lib/volumes";

interface Notice {
  id: number;
  kind: "ok" | "danger";
  text: string;
}

type Users = ReturnType<typeof usersByVolume>;
type Sizes = Map<string, VolumeUsage>;

/**
 * Create, remove and prune volumes on one server, with their dialogs and
 * result banners. Removing is permanent data loss, so every remove and
 * prune asks for an explicit "I understand" tick.
 */
export function useVolumeActions({
  serverId,
  production,
  volumes,
  usage,
  containers,
  onRemoved,
  onCreated,
}: {
  serverId: ServerId;
  production: boolean;
  volumes: VolumeSummary[] | undefined;
  usage: VolumeUsage[] | undefined;
  containers: ContainerSummary[] | undefined;
  onRemoved?: (failed: number) => void;
  onCreated?: (name: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const queryClient = useQueryClient();
  const [notices, setNotices] = useState<Notice[]>([]);
  const [createOpen, setCreateOpen] = useState(false);
  const [pruneOpen, setPruneOpen] = useState(false);
  const [removing, setRemoving] = useState<string[] | null>(null);
  const [busy, setBusy] = useState<Set<string>>(new Set());

  const notify = (kind: Notice["kind"], text: string) =>
    setNotices((n) => [...n.slice(-2), { id: Date.now() + Math.random(), kind, text }]);

  const refresh = () => {
    for (const key of ["volumes", "volumeUsage", "volume", "diskUsage"]) {
      void queryClient.invalidateQueries({ queryKey: [key, serverId] });
    }
  };

  const create = useMutation({
    mutationFn: (spec: VolumeCreate) => api.createVolume(serverId, spec),
    onSuccess: (v) => {
      setCreateOpen(false);
      notify("ok", t("volumes.created", { name: shortVolumeName(v.name) }));
      onCreated?.(v.name);
    },
    onSettled: refresh,
  });

  const remove = useMutation({
    mutationFn: async (names: string[]) => {
      const done: string[] = [];
      const failed: { name: string; error: CommandError }[] = [];
      for (const name of names) {
        try {
          await api.removeVolume(serverId, name);
          done.push(name);
        } catch (e) {
          failed.push({ name, error: e as CommandError });
        }
      }
      return { done, failed };
    },
    onMutate: (names) => setBusy(new Set(names)),
    onSuccess: ({ done, failed }) => {
      if (done.length === 1) notify("ok", t("volumes.removedOne", { name: shortVolumeName(done[0]) }));
      else if (done.length > 1) notify("ok", t("volumes.removedMany", { count: done.length }));
      if (failed.length > 0) {
        notify(
          "danger",
          t(failed.length === 1 ? "volumes.failedOne" : "volumes.failedMany", {
            count: failed.length,
            names: failed.map((f) => shortVolumeName(f.name)).join(", "),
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
    mutationFn: (all: boolean) => api.pruneVolumes(serverId, all),
    onSuccess: (r) =>
      notify(
        "ok",
        r.deleted.length === 0
          ? t("volumes.pruneNothing")
          : t("volumes.pruned", { count: r.deleted.length, size: formatBytes(r.spaceReclaimed, lang) }),
      ),
    onError: (e) => notify("danger", t("volumes.pruneFailed", { message: (e as unknown as CommandError).message })),
    onSettled: refresh,
  });

  const users = usersByVolume(containers);
  const sizes: Sizes = new Map((usage ?? []).map((u) => [u.name, u]));

  const dialogs = (
    <>
      {createOpen && (
        <CreateDialog
          existing={volumes?.map((v) => v.name) ?? []}
          pending={create.isPending}
          error={create.error as unknown as CommandError | null}
          onCancel={() => {
            setCreateOpen(false);
            create.reset();
          }}
          onCreate={(spec) => create.mutate(spec)}
        />
      )}
      {removing && (
        <RemoveDialog
          names={removing}
          production={production}
          users={users}
          sizes={sizes}
          onCancel={() => setRemoving(null)}
          onConfirm={(names) => {
            setRemoving(null);
            remove.mutate(names);
          }}
        />
      )}
      {pruneOpen && volumes && (
        <PruneDialog
          volumes={volumes}
          users={users}
          sizes={sizes}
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
      {prune.isPending && (
        <div className="banner banner-info" role="status">
          {t("volumes.pruning")}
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
    openCreate: () => {
      create.reset();
      setCreateOpen(true);
    },
    openPrune: () => setPruneOpen(true),
    requestRemove: (names: string[]) => names.length > 0 && setRemoving(names),
    pruning: prune.isPending,
    removing: remove.isPending,
    busy,
    users,
    sizes,
    dialogs,
    banners,
  };
}

export function useModal() {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dlg = ref.current;
    if (dlg && !dlg.open) dlg.showModal();
  }, []);
  return ref;
}

function CreateDialog({
  existing,
  pending,
  error,
  onCancel,
  onCreate,
}: {
  existing: string[];
  pending: boolean;
  error: CommandError | null;
  onCancel: () => void;
  onCreate: (spec: VolumeCreate) => void;
}) {
  const { t } = useTranslation();
  const uid = useId();
  const ref = useModal();
  const [name, setName] = useState("");
  const [driver, setDriver] = useState("local");
  const [labels, setLabels] = useState("");
  const [opts, setOpts] = useState("");
  const [touched, setTouched] = useState(false);

  const trimmed = name.trim();
  const nameError =
    trimmed === ""
      ? null
      : !isValidVolumeName(trimmed)
        ? t("volumes.nameInvalid")
        : existing.includes(trimmed)
          ? t("volumes.nameTaken")
          : null;
  const parsedLabels = parseKeyValues(labels);
  const parsedOpts = parseKeyValues(opts);
  const lineError = (p: ReturnType<typeof parseKeyValues>) =>
    "badLine" in p ? t("volumes.kvInvalid", { line: p.badLine }) : null;
  const valid =
    !nameError && "values" in parsedLabels && "values" in parsedOpts && driver.trim() !== "";
  const serverField = error?.code === "invalid" ? error.field : undefined;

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
          if (!valid || pending || !("values" in parsedLabels) || !("values" in parsedOpts)) return;
          onCreate({
            name: trimmed || null,
            driver: driver.trim() === "local" ? null : driver.trim(),
            labels: parsedLabels.values,
            driverOpts: parsedOpts.values,
          });
        }}
      >
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{t("volumes.createTitle")}</h1>
        </header>
        <div className="dialog-body">
          <label className="field">
            <span>{t("volumes.nameLabel")}</span>
            <input
              className="mono"
              value={name}
              onChange={(e) => setName(e.target.value)}
              onBlur={() => setTouched(true)}
              placeholder={t("volumes.namePlaceholder")}
              spellCheck={false}
              autoCapitalize="off"
              autoComplete="off"
              autoFocus
              aria-invalid={(touched && !!nameError) || serverField === "name" || undefined}
              aria-describedby={`${uid}-name-help`}
            />
            {touched && nameError && (
              <span className="field-error" role="alert">
                {nameError}
              </span>
            )}
          </label>
          <p id={`${uid}-name-help`} className="faint small">
            {trimmed === "" ? t("volumes.nameEmptyHelp") : t("volumes.nameHelp")}
          </p>
          <details className="advanced" open={driver !== "local" || labels !== "" || opts !== "" || undefined}>
            <summary>{t("volumes.advanced")}</summary>
            <label className="field">
              <span>{t("volumes.driverLabel")}</span>
              <input
                className="mono"
                value={driver}
                onChange={(e) => setDriver(e.target.value)}
                spellCheck={false}
                autoCapitalize="off"
                autoComplete="off"
              />
            </label>
            <label className="field">
              <span>{t("volumes.labelsLabel")}</span>
              <textarea
                className="mono"
                rows={3}
                value={labels}
                onChange={(e) => setLabels(e.target.value)}
                placeholder="team=web"
                spellCheck={false}
                aria-invalid={!!lineError(parsedLabels) || undefined}
              />
              {lineError(parsedLabels) && (
                <span className="field-error" role="alert">
                  {lineError(parsedLabels)}
                </span>
              )}
            </label>
            <label className="field">
              <span>{t("volumes.optsLabel")}</span>
              <textarea
                className="mono"
                rows={3}
                value={opts}
                onChange={(e) => setOpts(e.target.value)}
                placeholder={"type=nfs\no=addr=10.0.0.5,rw\ndevice=:/export/data"}
                spellCheck={false}
                aria-invalid={!!lineError(parsedOpts) || undefined}
              />
              {lineError(parsedOpts) && (
                <span className="field-error" role="alert">
                  {lineError(parsedOpts)}
                </span>
              )}
            </label>
            <p className="faint small">{t("volumes.optsHelp")}</p>
          </details>
          {error && (
            <p className="field-error" role="alert">
              {t("volumes.createFailed", { message: error.message })}
            </p>
          )}
        </div>
        <footer className="dialog-foot">
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel}>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-primary" disabled={!valid || pending}>
            {pending ? t("actions.working") : t("volumes.createSubmit")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

function RemoveDialog({
  names,
  production,
  users,
  sizes,
  onCancel,
  onConfirm,
}: {
  names: string[];
  production: boolean;
  users: Users;
  sizes: Sizes;
  onCancel: () => void;
  onConfirm: (names: string[]) => void;
}) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const uid = useId();
  const ref = useModal();
  const [understood, setUnderstood] = useState(false);
  // Docker refuses while any container, even a stopped one, mounts it.
  const inUse = names.filter((n) => (users.get(n)?.all.length ?? 0) > 0);
  const free = names.filter((n) => !inUse.includes(n));
  const many = names.length > 1;
  const title = many ? t("volumes.nVolumes", { count: names.length }) : shortVolumeName(names[0]);
  const known = free.map((n) => sizes.get(n)?.size).filter((s): s is number => s != null);
  const total = known.reduce((a, b) => a + b, 0);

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
          if (understood && free.length > 0) onConfirm(free);
        }}
      >
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{t("volumes.removeTitle", { name: title })}</h1>
        </header>
        <div className="dialog-body">
          {production && <p className="warn-text">{t("actions.productionWarning")}</p>}
          <p>{t("volumes.removeBody")}</p>
          {(many || inUse.length > 0) && (
            <ul className="confirm-list mono">
              {names.slice(0, 8).map((n) => {
                const u = users.get(n);
                return (
                  <li key={n} title={n}>
                    {shortVolumeName(n)}
                    {u && (
                      <span className="faint">
                        {" — "}
                        {t("volumes.usedByNames", { names: u.all.map((x) => x.container.name).join(", ") })}
                      </span>
                    )}
                  </li>
                );
              })}
              {names.length > 8 && <li className="faint">{t("volumes.andMore", { count: names.length - 8 })}</li>}
            </ul>
          )}
          {inUse.length > 0 && (
            <p className="warn-text">
              {free.length > 0
                ? t("volumes.someInUse", { count: inUse.length })
                : inUse.length === 1
                  ? t("volumes.allInUseOne")
                  : t("volumes.allInUseMany", { count: inUse.length })}
            </p>
          )}
          {free.length > 0 && known.length > 0 && (
            <p className="faint small">{t("volumes.removeSize", { size: formatBytes(total, lang) })}</p>
          )}
          {free.length > 0 && (
            <div className="checks-col">
              <label className="check">
                <input type="checkbox" checked={understood} onChange={(e) => setUnderstood(e.target.checked)} />
                {free.length === 1
                  ? t("volumes.understandOne")
                  : t("volumes.understandMany", { count: free.length })}
              </label>
            </div>
          )}
        </div>
        <footer className="dialog-foot">
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel} autoFocus>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-danger" disabled={!understood || free.length === 0}>
            {free.length > 0 && free.length < names.length
              ? t("volumes.removeN", { count: free.length })
              : t("actions.verbs.remove")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

function PruneDialog({
  volumes,
  users,
  sizes,
  production,
  onCancel,
  onConfirm,
}: {
  volumes: VolumeSummary[];
  users: Users;
  sizes: Sizes;
  production: boolean;
  onCancel: () => void;
  onConfirm: (all: boolean) => void;
}) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const uid = useId();
  const ref = useModal();
  const [all, setAll] = useState(false);
  const [understood, setUnderstood] = useState(false);
  // Prefer the daemon's ref count; the container list may be a poll behind.
  const unused = volumes.filter((v) => (sizes.get(v.name)?.refCount ?? users.get(v.name)?.all.length ?? 0) === 0);
  const anon = unused.filter((v) => v.anonymous);
  const picked = all ? unused : anon;
  const known = picked.map((v) => sizes.get(v.name)?.size).filter((s): s is number => s != null);
  const size = known.reduce((a, b) => a + b, 0);
  const option = (value: boolean, label: string, list: VolumeSummary[]) => (
    <label className="radio">
      <input
        type="radio"
        name={`${uid}-mode`}
        checked={all === value}
        onChange={() => {
          setAll(value);
          setUnderstood(false);
        }}
      />
      <span>
        {label} <span className="faint">· {t("volumes.nVolumes", { count: list.length })}</span>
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
          if (picked.length > 0 && understood) onConfirm(all);
        }}
      >
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{t("volumes.pruneTitle")}</h1>
        </header>
        <div className="dialog-body">
          {production && <p className="warn-text">{t("actions.productionWarning")}</p>}
          <fieldset className="auth">
            <legend className="sr-only">{t("volumes.pruneMode")}</legend>
            {option(false, t("volumes.pruneAnonymous"), anon)}
            {option(true, t("volumes.pruneAll"), unused)}
          </fieldset>
          {all && unused.some((v) => !v.anonymous) && <p className="warn-text">{t("volumes.pruneAllWarn")}</p>}
          <p>
            {picked.length === 0
              ? t("volumes.pruneNothing")
              : known.length > 0
                ? t("volumes.pruneEstimate", { count: picked.length, size: formatBytes(size, lang) })
                : t("volumes.pruneEstimateNoSize", { count: picked.length })}
          </p>
          {picked.length > 0 && (
            <ul className="confirm-list mono">
              {picked.slice(0, 8).map((v) => {
                const s = sizes.get(v.name)?.size;
                return (
                  <li key={v.name} title={v.name}>
                    {shortVolumeName(v.name)}
                    {s != null && <span className="faint"> · {formatBytes(s, lang)}</span>}
                  </li>
                );
              })}
              {picked.length > 8 && <li className="faint">{t("volumes.andMore", { count: picked.length - 8 })}</li>}
            </ul>
          )}
          {picked.length > 0 && (
            <div className="checks-col">
              <label className="check">
                <input type="checkbox" checked={understood} onChange={(e) => setUnderstood(e.target.checked)} />
                {picked.length === 1
                  ? t("volumes.understandOne")
                  : t("volumes.understandMany", { count: picked.length })}
              </label>
            </div>
          )}
        </div>
        <footer className="dialog-foot">
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel} autoFocus>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-danger" disabled={picked.length === 0 || !understood}>
            {t("volumes.pruneSubmit")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

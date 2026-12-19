import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type {
  CommandError,
  ContainerSummary,
  NetworkConnect,
  NetworkCreate,
  NetworkSummary,
  ServerId,
} from "../api/types";
import {
  ACTIVE_STATES,
  cidrContains,
  isBlockStart,
  isValidAlias,
  isValidNetworkName,
  linksTo,
  parseCidr,
  parseIp,
  usersByNetwork,
} from "../lib/networks";
import { parseKeyValues } from "../lib/volumes";
import { useModal } from "./VolumeActions";

interface Notice {
  id: number;
  kind: "ok" | "danger";
  text: string;
}

type Users = ReturnType<typeof usersByNetwork>;
type Net = Pick<NetworkSummary, "id" | "name" | "driver" | "builtin" | "pools" | "composeProject">;

/** A network no running container holds and that Docker lets go of. */
const removable = (n: Pick<NetworkSummary, "id" | "builtin">, users: Users) =>
  !n.builtin && (users.get(n.id)?.active ?? 0) === 0;

/** Names of the running containers attached to `n`. */
const runningOn = (n: Pick<NetworkSummary, "id">, users: Users) =>
  (users.get(n.id)?.all ?? []).filter((u) => ACTIVE_STATES.has(u.container.state)).map((u) => u.container.name);

/** The subnet set for a network, when a fixed address can be asked for. */
function userSubnet(n: Net): string | null {
  if (n.builtin || n.driver === "host" || n.driver === "null") return null;
  return n.pools.find((p) => p.subnet)?.subnet ?? null;
}

/**
 * Create, remove, prune, connect and disconnect on one server, with their
 * dialogs and result banners. Removing a network loses no data, but a
 * stopped container still attached to it will not start afterwards, so
 * that case asks for an explicit tick.
 */
export function useNetworkActions({
  serverId,
  production,
  networks,
  containers,
  onRemoved,
}: {
  serverId: ServerId;
  production: boolean;
  networks: NetworkSummary[] | undefined;
  containers: ContainerSummary[] | undefined;
  onRemoved?: (failed: number) => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [notices, setNotices] = useState<Notice[]>([]);
  const [createOpen, setCreateOpen] = useState(false);
  const [pruneOpen, setPruneOpen] = useState(false);
  const [removing, setRemoving] = useState<string[] | null>(null);
  const [connecting, setConnecting] = useState<Net | null>(null);
  const [leaving, setLeaving] = useState<{ network: Net; container: ContainerSummary } | null>(null);
  const [busy, setBusy] = useState<Set<string>>(new Set());

  const notify = (kind: Notice["kind"], text: string) =>
    setNotices((n) => [...n.slice(-2), { id: Date.now() + Math.random(), kind, text }]);

  const refresh = () => {
    for (const key of ["networks", "network", "containers", "container"]) {
      void queryClient.invalidateQueries({ queryKey: [key, serverId] });
    }
  };
  const nameOf = (id: string) => networks?.find((n) => n.id === id)?.name ?? id.slice(0, 12);

  const create = useMutation({
    mutationFn: (spec: NetworkCreate) => api.createNetwork(serverId, spec),
    onSuccess: (n) => {
      setCreateOpen(false);
      notify("ok", t("networks.created", { name: n.name }));
    },
    onSettled: refresh,
  });

  const remove = useMutation({
    mutationFn: async (ids: string[]) => {
      const done: string[] = [];
      const failed: { id: string; error: CommandError }[] = [];
      for (const id of ids) {
        try {
          await api.removeNetwork(serverId, id);
          done.push(id);
        } catch (e) {
          failed.push({ id, error: e as CommandError });
        }
      }
      return { done, failed };
    },
    onMutate: (ids) => setBusy(new Set(ids)),
    onSuccess: ({ done, failed }) => {
      if (done.length === 1) notify("ok", t("networks.removedOne", { name: nameOf(done[0]) }));
      else if (done.length > 1) notify("ok", t("networks.removedMany", { count: done.length }));
      if (failed.length > 0) {
        notify(
          "danger",
          t(failed.length === 1 ? "networks.failedOne" : "networks.failedMany", {
            count: failed.length,
            names: failed.map((f) => nameOf(f.id)).join(", "),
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
    mutationFn: () => api.pruneNetworks(serverId),
    onSuccess: (r) =>
      notify(
        "ok",
        r.deleted.length === 0 ? t("networks.pruneNothing") : t("networks.pruned", { count: r.deleted.length }),
      ),
    onError: (e) => notify("danger", t("networks.pruneFailed", { message: (e as unknown as CommandError).message })),
    onSettled: refresh,
  });

  const connect = useMutation({
    mutationFn: ({ network, spec }: { network: Net; spec: NetworkConnect; label: string }) =>
      api.connectNetwork(serverId, network.id, spec),
    onSuccess: (_, v) => {
      setConnecting(null);
      notify("ok", t("networks.connected", { container: v.label, network: v.network.name }));
    },
    onSettled: refresh,
  });

  const disconnect = useMutation({
    mutationFn: ({ network, container }: { network: Net; container: ContainerSummary }) =>
      api.disconnectNetwork(serverId, network.id, container.id, false),
    onMutate: ({ container }) => setBusy(new Set([container.id])),
    onSuccess: (_, v) =>
      notify("ok", t("networks.disconnected", { container: v.container.name, network: v.network.name })),
    onError: (e) =>
      notify("danger", t("networks.disconnectFailed", { message: (e as unknown as CommandError).message })),
    onSettled: () => {
      setBusy(new Set());
      refresh();
    },
  });

  const users = usersByNetwork(containers, networks);

  const dialogs = (
    <>
      {createOpen && (
        <CreateDialog
          existing={networks?.map((n) => n.name) ?? []}
          pending={create.isPending}
          error={create.error as unknown as CommandError | null}
          onCancel={() => {
            setCreateOpen(false);
            create.reset();
          }}
          onCreate={(spec) => create.mutate(spec)}
        />
      )}
      {removing && networks && (
        <RemoveDialog
          targets={networks.filter((n) => removing.includes(n.id))}
          production={production}
          users={users}
          onCancel={() => setRemoving(null)}
          onConfirm={(ids) => {
            setRemoving(null);
            remove.mutate(ids);
          }}
        />
      )}
      {pruneOpen && networks && (
        <PruneDialog
          networks={networks}
          users={users}
          production={production}
          onCancel={() => setPruneOpen(false)}
          onConfirm={() => {
            setPruneOpen(false);
            prune.mutate();
          }}
        />
      )}
      {connecting && (
        <ConnectDialog
          network={connecting}
          containers={containers ?? []}
          pending={connect.isPending}
          error={connect.error as unknown as CommandError | null}
          onCancel={() => {
            setConnecting(null);
            connect.reset();
          }}
          onConnect={(spec, label) => connect.mutate({ network: connecting, spec, label })}
        />
      )}
      {leaving && (
        <DisconnectDialog
          network={leaving.network}
          container={leaving.container}
          production={production}
          onCancel={() => setLeaving(null)}
          onConfirm={() => {
            disconnect.mutate(leaving);
            setLeaving(null);
          }}
        />
      )}
    </>
  );

  const banners = (
    <>
      {prune.isPending && (
        <div className="banner banner-info" role="status">
          {t("networks.pruning")}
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
    requestRemove: (ids: string[]) => ids.length > 0 && setRemoving(ids),
    openConnect: (network: Net) => {
      connect.reset();
      setConnecting(network);
    },
    requestDisconnect: (network: Net, container: ContainerSummary) => setLeaving({ network, container }),
    pruning: prune.isPending,
    removing: remove.isPending,
    busy,
    users,
    dialogs,
    banners,
  };
}

/** Error under a field: local check first, then the server's for that field. */
function FieldError({ text }: { text: string | null }) {
  return text ? (
    <span className="field-error" role="alert">
      {text}
    </span>
  ) : null;
}

const DRIVERS = ["bridge", "overlay", "macvlan", "ipvlan"];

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
  onCreate: (spec: NetworkCreate) => void;
}) {
  const { t } = useTranslation();
  const uid = useId();
  const ref = useModal();
  const [name, setName] = useState("");
  const [driver, setDriver] = useState("bridge");
  const [internal, setInternal] = useState(false);
  const [attachable, setAttachable] = useState(false);
  const [ipv6, setIpv6] = useState(false);
  const [subnet, setSubnet] = useState("");
  const [gateway, setGateway] = useState("");
  const [ipRange, setIpRange] = useState("");
  const [labels, setLabels] = useState("");
  const [opts, setOpts] = useState("");
  const [touched, setTouched] = useState(false);

  const n = name.trim();
  const nameError = !n
    ? touched
      ? t("networks.nameInvalid")
      : null
    : !isValidNetworkName(n)
      ? t("networks.nameInvalid")
      : existing.includes(n)
        ? t("networks.nameTaken")
        : null;

  const s = subnet.trim();
  const g = gateway.trim();
  const r = ipRange.trim();
  const block = s ? parseCidr(s) : null;
  let subnetError: string | null = null;
  if (s && !block) subnetError = t("networks.subnetInvalid");
  else if (block && !isBlockStart(block)) {
    // Suggest the block the address lies in.
    const bits = block.ip.v6 ? 128n : 32n;
    const all = (1n << bits) - 1n;
    const start = block.ip.value & ((all << (bits - BigInt(block.prefix))) & all);
    const text = block.ip.v6
      ? null
      : `${[24n, 16n, 8n, 0n].map((x) => String((start >> x) & 255n)).join(".")}/${block.prefix}`;
    subnetError = text ? t("networks.subnetNotBlock", { block: text }) : t("networks.subnetInvalid");
  } else if (block?.ip.v6 && !ipv6) subnetError = t("networks.subnetV6");
  const gwIp = g ? parseIp(g) : null;
  const gatewayError = !g
    ? null
    : !s
      ? t("networks.needSubnet")
      : !gwIp || (block && !cidrContains(block, gwIp))
        ? t("networks.gatewayInvalid")
        : null;
  const range = r ? parseCidr(r) : null;
  const rangeError = !r
    ? null
    : !s
      ? t("networks.needSubnet")
      : !range || (block && (range.prefix < block.prefix || !cidrContains(block, range.ip)))
        ? t("networks.ipRangeInvalid")
        : null;

  const parsedLabels = parseKeyValues(labels);
  const parsedOpts = parseKeyValues(opts);
  const lineError = (p: ReturnType<typeof parseKeyValues>) =>
    "badLine" in p ? t("networks.kvInvalid", { line: p.badLine }) : null;
  const valid =
    !!n &&
    !nameError &&
    !subnetError &&
    !gatewayError &&
    !rangeError &&
    "values" in parsedLabels &&
    "values" in parsedOpts &&
    driver.trim() !== "";
  // The server's own check, when it disagrees with ours.
  const serverField = error?.code === "invalid" ? error.field : undefined;
  const serverError = (field: string) => (serverField === field ? error!.message : null);
  const advancedOpen = driver !== "bridge" || attachable || ipv6 || labels !== "" || opts !== "";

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
            name: n,
            driver: driver.trim() === "bridge" ? null : driver.trim(),
            internal,
            attachable,
            ipv6,
            subnet: s || null,
            gateway: g || null,
            ipRange: r || null,
            labels: parsedLabels.values,
            options: parsedOpts.values,
          });
        }}
      >
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{t("networks.createTitle")}</h1>
        </header>
        <div className="dialog-body">
          <label className="field">
            <span>{t("networks.nameLabel")}</span>
            <input
              className="mono"
              value={name}
              onChange={(e) => setName(e.target.value)}
              onBlur={() => n && setTouched(true)}
              placeholder={t("networks.namePlaceholder")}
              spellCheck={false}
              autoCapitalize="off"
              autoComplete="off"
              autoFocus
              aria-invalid={!!nameError || serverField === "name" || undefined}
              aria-describedby={`${uid}-name-help`}
            />
            <FieldError text={nameError ?? serverError("name")} />
          </label>
          <p id={`${uid}-name-help`} className="faint small">
            {t("networks.nameHelp")}
          </p>

          <div className="checks-col">
            <label className="check">
              <input type="checkbox" checked={internal} onChange={(e) => setInternal(e.target.checked)} />
              {t("networks.internalLabel")}
            </label>
          </div>

          <fieldset className="ipam">
            <legend>{t("networks.ipamTitle")}</legend>
            <label className="field">
              <span>{t("networks.subnetLabel")}</span>
              <input
                className="mono"
                value={subnet}
                onChange={(e) => setSubnet(e.target.value)}
                placeholder={t("networks.subnetPlaceholder")}
                spellCheck={false}
                autoComplete="off"
                aria-invalid={!!subnetError || serverField === "subnet" || undefined}
                aria-describedby={`${uid}-subnet-help`}
              />
              <FieldError text={subnetError ?? serverError("subnet")} />
            </label>
            <p id={`${uid}-subnet-help`} className="faint small">
              {t("networks.subnetHelp")}
            </p>
            <div className="field-row">
              <label className="field">
                <span>{t("networks.gatewayLabel")}</span>
                <input
                  className="mono"
                  value={gateway}
                  onChange={(e) => setGateway(e.target.value)}
                  placeholder={t("networks.gatewayPlaceholder")}
                  spellCheck={false}
                  autoComplete="off"
                  aria-invalid={!!gatewayError || serverField === "gateway" || undefined}
                />
                <FieldError text={gatewayError ?? serverError("gateway")} />
              </label>
              <label className="field">
                <span>{t("networks.ipRangeLabel")}</span>
                <input
                  className="mono"
                  value={ipRange}
                  onChange={(e) => setIpRange(e.target.value)}
                  placeholder={t("networks.ipRangePlaceholder")}
                  spellCheck={false}
                  autoComplete="off"
                  aria-invalid={!!rangeError || serverField === "ipRange" || undefined}
                />
                <FieldError text={rangeError ?? serverError("ipRange")} />
              </label>
            </div>
          </fieldset>

          <details className="advanced" open={advancedOpen || undefined}>
            <summary>{t("networks.advanced")}</summary>
            <label className="field">
              <span>{t("networks.driverLabel")}</span>
              <input
                className="mono"
                value={driver}
                onChange={(e) => setDriver(e.target.value)}
                list={`${uid}-drivers`}
                spellCheck={false}
                autoCapitalize="off"
                autoComplete="off"
                aria-describedby={`${uid}-driver-help`}
              />
              <datalist id={`${uid}-drivers`}>
                {DRIVERS.map((d) => (
                  <option key={d} value={d} />
                ))}
              </datalist>
              <FieldError text={serverError("driver")} />
            </label>
            <p id={`${uid}-driver-help`} className="faint small">
              {t("networks.driverHelp")}
            </p>
            <div className="checks-col">
              <label className="check">
                <input type="checkbox" checked={attachable} onChange={(e) => setAttachable(e.target.checked)} />
                {t("networks.attachableLabel")}
              </label>
              <label className="check">
                <input type="checkbox" checked={ipv6} onChange={(e) => setIpv6(e.target.checked)} />
                {t("networks.ipv6Label")}
              </label>
            </div>
            <label className="field">
              <span>{t("networks.labelsLabel")}</span>
              <textarea
                className="mono"
                rows={2}
                value={labels}
                onChange={(e) => setLabels(e.target.value)}
                placeholder="team=web"
                spellCheck={false}
                aria-invalid={!!lineError(parsedLabels) || undefined}
              />
              <FieldError text={lineError(parsedLabels)} />
            </label>
            <label className="field">
              <span>{t("networks.optsLabel")}</span>
              <textarea
                className="mono"
                rows={2}
                value={opts}
                onChange={(e) => setOpts(e.target.value)}
                placeholder={t("networks.optsPlaceholder")}
                spellCheck={false}
                aria-invalid={!!lineError(parsedOpts) || undefined}
              />
              <FieldError text={lineError(parsedOpts)} />
            </label>
          </details>
          {error && !serverField && (
            <p className="field-error" role="alert">
              {t("networks.createFailed", { message: error.message })}
            </p>
          )}
        </div>
        <footer className="dialog-foot">
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel}>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-primary" disabled={!valid || pending}>
            {pending ? t("actions.working") : t("networks.createSubmit")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

/** Stopped containers attached to these networks: they will not start after. */
function StoppedUsers({ networks, users }: { networks: NetworkSummary[]; users: Users }) {
  const { t } = useTranslation();
  const rows = networks.flatMap((n) =>
    (users.get(n.id)?.all ?? [])
      .filter((u) => !ACTIVE_STATES.has(u.container.state))
      .map((u) => ({ net: n.name, ct: u.container.name })),
  );
  if (rows.length === 0) return null;
  return (
    <>
      <p className="warn-text">{t("networks.stoppedWarn")}</p>
      <ul className="confirm-list mono">
        {rows.slice(0, 8).map((r) => (
          <li key={`${r.net}/${r.ct}`}>
            {r.ct} <span className="faint">→ {r.net}</span>
          </li>
        ))}
      </ul>
    </>
  );
}

const hasStoppedUsers = (networks: NetworkSummary[], users: Users) =>
  networks.some((n) => (users.get(n.id)?.all ?? []).some((u) => !ACTIVE_STATES.has(u.container.state)));

function RemoveDialog({
  targets,
  production,
  users,
  onCancel,
  onConfirm,
}: {
  targets: NetworkSummary[];
  production: boolean;
  users: Users;
  onCancel: () => void;
  onConfirm: (ids: string[]) => void;
}) {
  const { t } = useTranslation();
  const uid = useId();
  const ref = useModal();
  const [understood, setUnderstood] = useState(false);
  const builtin = targets.filter((n) => n.builtin);
  const active = targets.filter((n) => !n.builtin && !removable(n, users));
  const free = targets.filter((n) => removable(n, users));
  const many = targets.length > 1;
  const stopped = hasStoppedUsers(free, users);
  const ok = free.length > 0 && (!stopped || understood);
  const title = many ? t("networks.nNetworks", { count: targets.length }) : (targets[0]?.name ?? "");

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
          if (ok) onConfirm(free.map((n) => n.id));
        }}
      >
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{t("networks.removeTitle", { name: title })}</h1>
        </header>
        <div className="dialog-body">
          {production && <p className="warn-text">{t("actions.productionWarning")}</p>}
          <p>{t("networks.removeBody")}</p>
          {many && (
            <ul className="confirm-list mono">
              {targets.slice(0, 8).map((n) => (
                <li key={n.id}>
                  {n.name}
                  {n.builtin ? (
                    <span className="faint"> — {t("networks.builtinBadge")}</span>
                  ) : !removable(n, users) ? (
                    <span className="faint"> — {runningOn(n, users).join(", ")}</span>
                  ) : null}
                </li>
              ))}
              {targets.length > 8 && (
                <li className="faint">{t("networks.andMore", { count: targets.length - 8 })}</li>
              )}
            </ul>
          )}
          {free.length === 0 ? (
            <p className="warn-text">
              {many
                ? t("networks.blockedMany")
                : t("networks.blockedOne", { names: runningOn(targets[0], users).join(", ") })}
            </p>
          ) : (
            <>
              {builtin.length > 0 && <p className="faint small">{t("networks.skipBuiltin", { count: builtin.length })}</p>}
              {active.length > 0 && <p className="warn-text">{t("networks.skipActive", { count: active.length })}</p>}
            </>
          )}
          <StoppedUsers networks={free} users={users} />
          {free.some((n) => n.composeProject) && <p className="faint small">{t("networks.composeNote")}</p>}
          {stopped && (
            <div className="checks-col">
              <label className="check">
                <input type="checkbox" checked={understood} onChange={(e) => setUnderstood(e.target.checked)} />
                {t("networks.understandStopped")}
              </label>
            </div>
          )}
        </div>
        <footer className="dialog-foot">
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel} autoFocus>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-danger" disabled={!ok}>
            {free.length > 0 && free.length < targets.length
              ? t("networks.removeN", { count: free.length })
              : t("actions.verbs.remove")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

function PruneDialog({
  networks,
  users,
  production,
  onCancel,
  onConfirm,
}: {
  networks: NetworkSummary[];
  users: Users;
  production: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const { t } = useTranslation();
  const uid = useId();
  const ref = useModal();
  const [understood, setUnderstood] = useState(false);
  const picked = networks.filter((n) => removable(n, users));
  const stopped = hasStoppedUsers(picked, users);
  const ok = picked.length > 0 && (!stopped || understood);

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
          if (ok) onConfirm();
        }}
      >
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{t("networks.pruneTitle")}</h1>
        </header>
        <div className="dialog-body">
          {production && <p className="warn-text">{t("actions.productionWarning")}</p>}
          <p>{t("networks.pruneBody")}</p>
          {picked.length === 0 ? (
            <p>{t("networks.pruneNothing")}</p>
          ) : (
            <>
              <p>{t("networks.pruneEstimate", { count: picked.length })}</p>
              <ul className="confirm-list mono">
                {picked.slice(0, 8).map((n) => (
                  <li key={n.id}>{n.name}</li>
                ))}
                {picked.length > 8 && <li className="faint">{t("networks.andMore", { count: picked.length - 8 })}</li>}
              </ul>
            </>
          )}
          <StoppedUsers networks={picked} users={users} />
          {stopped && (
            <div className="checks-col">
              <label className="check">
                <input type="checkbox" checked={understood} onChange={(e) => setUnderstood(e.target.checked)} />
                {t("networks.understandStopped")}
              </label>
            </div>
          )}
        </div>
        <footer className="dialog-foot">
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel} autoFocus>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-danger" disabled={!ok}>
            {t("networks.pruneSubmit")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

function ConnectDialog({
  network,
  containers,
  pending,
  error,
  onCancel,
  onConnect,
}: {
  network: Net;
  containers: ContainerSummary[];
  pending: boolean;
  error: CommandError | null;
  onCancel: () => void;
  onConnect: (spec: NetworkConnect, label: string) => void;
}) {
  const { t } = useTranslation();
  const uid = useId();
  const ref = useModal();
  const candidates = containers
    .filter((c) => !c.networks?.some((l) => linksTo(l, network)))
    .sort((a, b) => a.name.localeCompare(b.name));
  const [picked, setPicked] = useState(candidates[0]?.id ?? "");
  const [aliases, setAliases] = useState("");
  const [ip, setIp] = useState("");
  const subnet = userSubnet(network);
  const block = subnet ? parseCidr(subnet) : null;

  const aliasList = aliases
    .split(",")
    .map((a) => a.trim())
    .filter(Boolean);
  const aliasError = aliasList.some((a) => !isValidAlias(a)) ? t("networks.aliasesInvalid") : null;
  const ipText = ip.trim();
  const parsedIp = ipText ? parseIp(ipText) : null;
  const ipError =
    ipText && (!parsedIp || parsedIp.v6 || !block || !cidrContains(block, parsedIp))
      ? t("networks.ipv4Invalid", { subnet: subnet ?? "" })
      : null;
  const target = candidates.find((c) => c.id === picked);
  const valid = !!target && !aliasError && !ipError;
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
          if (!valid || pending || !target) return;
          onConnect({ container: target.id, aliases: aliasList, ipv4: ipText || null }, target.name);
        }}
      >
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{t("networks.connectTitle", { name: network.name })}</h1>
        </header>
        <div className="dialog-body">
          {candidates.length === 0 ? (
            <p>{t("networks.noCandidates")}</p>
          ) : (
            <>
              <label className="field">
                <span>{t("networks.containerLabel")}</span>
                <select value={picked} onChange={(e) => setPicked(e.target.value)} autoFocus>
                  {candidates.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.name}
                      {ACTIVE_STATES.has(c.state) ? "" : ` (${t("networks.stoppedSuffix")})`}
                    </option>
                  ))}
                </select>
                <FieldError text={serverField === "container" ? error!.message : null} />
              </label>
              {target && !ACTIVE_STATES.has(target.state) && (
                <p className="faint small">{t("networks.stoppedNote")}</p>
              )}
              <label className="field">
                <span>{t("networks.aliasesLabel")}</span>
                <input
                  className="mono"
                  value={aliases}
                  onChange={(e) => setAliases(e.target.value)}
                  placeholder={t("networks.aliasesPlaceholder")}
                  spellCheck={false}
                  autoCapitalize="off"
                  autoComplete="off"
                  aria-invalid={!!aliasError || serverField === "aliases" || undefined}
                />
                <FieldError text={aliasError ?? (serverField === "aliases" ? error!.message : null)} />
              </label>
              <label className="field">
                <span>{t("networks.ipv4Label")}</span>
                <input
                  className="mono"
                  value={ip}
                  onChange={(e) => setIp(e.target.value)}
                  placeholder={subnet ? t("networks.ipv4Placeholder") : "—"}
                  disabled={!subnet}
                  spellCheck={false}
                  autoComplete="off"
                  aria-invalid={!!ipError || serverField === "ipv4" || undefined}
                  aria-describedby={`${uid}-ip-help`}
                />
                <FieldError text={ipError ?? (serverField === "ipv4" ? error!.message : null)} />
              </label>
              <p id={`${uid}-ip-help`} className="faint small">
                {subnet ? t("networks.ipv4Help", { subnet }) : t("networks.ipv4NoSubnet")}
              </p>
            </>
          )}
          {error && !serverField && (
            <p className="field-error" role="alert">
              {t("networks.connectFailed", { message: error.message })}
            </p>
          )}
        </div>
        <footer className="dialog-foot">
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel}>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-primary" disabled={!valid || pending}>
            {pending ? t("actions.working") : t("networks.connectSubmit")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

function DisconnectDialog({
  network,
  container,
  production,
  onCancel,
  onConfirm,
}: {
  network: Net;
  container: ContainerSummary;
  production: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const { t } = useTranslation();
  const uid = useId();
  const ref = useModal();
  const running = ACTIVE_STATES.has(container.state);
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
          <h1 id={`${uid}-title`}>
            {t("networks.disconnectTitle", { container: container.name, network: network.name })}
          </h1>
        </header>
        <div className="dialog-body">
          {production && running && <p className="warn-text">{t("actions.productionWarning")}</p>}
          <p>{running ? t("networks.disconnectBody") : t("networks.disconnectStopped")}</p>
        </div>
        <footer className="dialog-foot">
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel} autoFocus>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-danger">
            {t("networks.disconnectSubmit")}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

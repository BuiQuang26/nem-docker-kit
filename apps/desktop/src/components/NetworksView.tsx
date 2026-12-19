import { useQuery } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { ContainerSummary, NetworkSummary, ServerId } from "../api/types";
import { formatRelative } from "../lib/format";
import { subnetsOf } from "../lib/networks";
import { Icon } from "./Icon";
import { RowMenu } from "./ImagesView";
import { useNetworkActions } from "./NetworkActions";

type Filter = "all" | "inUse" | "unused" | "builtin";
const FILTERS: Filter[] = ["all", "inUse", "unused", "builtin"];
type SortKey = "name" | "created";

interface Props {
  serverId: ServerId;
  production: boolean;
  containers: ContainerSummary[] | undefined;
  onOpen: (id: string) => void;
}

export function NetworksView({ serverId, production, containers, onOpen }: Props) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({ key: "name", desc: false });
  const [picked, setPicked] = useState<Set<string>>(new Set());

  const networks = useQuery({
    queryKey: ["networks", serverId],
    queryFn: () => api.listNetworks(serverId),
    refetchInterval: 60_000,
  });
  const actions = useNetworkActions({
    serverId,
    production,
    networks: networks.data,
    containers,
    onRemoved: () => setPicked(new Set()),
  });

  const list = useMemo(() => networks.data ?? [], [networks.data]);
  const usersOf = (n: NetworkSummary) => actions.users.get(n.id) ?? { all: [], active: 0 };
  const matches = (n: NetworkSummary, f: Filter) =>
    f === "all" ||
    (f === "builtin"
      ? n.builtin
      : f === "inUse"
        ? usersOf(n).all.length > 0
        : !n.builtin && usersOf(n).all.length === 0);
  const counts = Object.fromEntries(FILTERS.map((f) => [f, list.filter((n) => matches(n, f)).length])) as Record<
    Filter,
    number
  >;

  const q = query.trim().toLowerCase();
  const dir = sort.desc ? -1 : 1;
  const rows = list
    .filter((n) => matches(n, filter))
    .filter(
      (n) =>
        !q ||
        `${n.name} ${n.driver} ${n.composeProject ?? ""} ${subnetsOf(n).join(" ")} ${n.id.slice(0, 12)}`
          .toLowerCase()
          .includes(q),
    )
    .sort((a, b) => {
      if (sort.key === "created") return dir * (a.created - b.created);
      // Docker's own networks sort after the ones people made.
      if (a.builtin !== b.builtin) return a.builtin ? 1 : -1;
      return dir * a.name.localeCompare(b.name);
    });

  // Built-in networks cannot be removed, so they cannot be picked either.
  const selectable = (n: NetworkSummary) => !n.builtin;
  const selected = list.filter((n) => picked.has(n.id) && selectable(n)).map((n) => n.id);
  const visible = rows.filter(selectable).map((n) => n.id);
  const pickedHere = visible.filter((k) => picked.has(k)).length;
  const toggle = (keys: string[], on: boolean) =>
    setPicked((prev) => {
      const next = new Set(prev);
      for (const k of keys) {
        if (on) next.add(k);
        else next.delete(k);
      }
      return next;
    });

  const sortBy = (key: SortKey) =>
    setSort((s) => (s.key === key ? { key, desc: !s.desc } : { key, desc: key !== "name" }));
  const ariaSort = (key: SortKey) => (sort.key === key ? (sort.desc ? "descending" : "ascending") : undefined);
  const sortHead = (key: SortKey, label: string) => (
    <button type="button" className="sort-btn" onClick={() => sortBy(key)}>
      {label}
      {sort.key === key && <span aria-hidden="true">{sort.desc ? "↓" : "↑"}</span>}
    </button>
  );

  return (
    <>
      <div className="toolbar">
        <label className="search">
          <Icon name="search" />
          <span className="sr-only">{t("networks.filterLabel")}</span>
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("networks.filterPlaceholder")}
          />
        </label>
        <div className="chips">
          {FILTERS.map((f) => (
            <button
              key={f}
              type="button"
              className="chip"
              aria-pressed={filter === f}
              onClick={() => setFilter(f)}
            >
              {t(`networks.chips.${f}`)} {networks.data ? counts[f] : ""}
            </button>
          ))}
        </div>
        <div className="toolbar-actions">
          <button
            type="button"
            className="btn"
            onClick={actions.openPrune}
            disabled={!networks.data || actions.pruning}
          >
            {t("networks.prune")}
          </button>
          <button type="button" className="btn btn-primary" onClick={actions.openCreate}>
            <Icon name="plus" />
            {t("networks.create")}
          </button>
        </div>
      </div>

      {selected.length > 0 && (
        <div className="bulk-bar" role="region" aria-label={t("images.bulkLabel")}>
          <strong>{t("images.selected", { count: selected.length })}</strong>
          <button
            type="button"
            className="btn btn-sm btn-ghost-danger"
            disabled={actions.removing}
            onClick={() => actions.requestRemove(selected)}
          >
            {t("actions.verbs.remove")}
          </button>
          <button type="button" className="link" onClick={() => setPicked(new Set())}>
            {t("images.clearSelection")}
          </button>
        </div>
      )}
      <div className="banners">{actions.banners}</div>

      <div className="groups">
        {networks.error ? (
          <div className="empty" role="alert">
            <p className="mono faint">{(networks.error as unknown as { message?: string }).message}</p>
            <p>
              <button type="button" className="btn" onClick={() => void networks.refetch()}>
                {t("errors.retry")}
              </button>
            </p>
          </div>
        ) : !networks.data ? (
          <p className="empty">{t("loading")}</p>
        ) : (
          <section className="group" aria-label={t("tabs.networks")}>
            <div className="group-head">
              <h2>{t("networks.listTitle")}</h2>
              <span className="meta">
                {t("networks.summary", { count: list.length })}
                {counts.unused > 0 && ` · ${t("networks.unusedCount", { count: counts.unused })}`}
              </span>
            </div>
            {rows.length === 0 ? (
              <div className="empty">{list.length === 0 ? t("networks.none") : t("networks.empty")}</div>
            ) : (
              <div className="table-wrap">
                <table className="t">
                  <thead>
                    <tr>
                      <th scope="col" style={{ width: "40px" }}>
                        <input
                          type="checkbox"
                          aria-label={t("networks.selectAll")}
                          disabled={visible.length === 0}
                          checked={pickedHere > 0 && pickedHere === visible.length}
                          ref={(el) => {
                            if (el) el.indeterminate = pickedHere > 0 && pickedHere < visible.length;
                          }}
                          onChange={(e) => toggle(visible, e.target.checked)}
                        />
                      </th>
                      <th scope="col" aria-sort={ariaSort("name")}>
                        {sortHead("name", t("networks.cols.name"))}
                      </th>
                      <th scope="col" style={{ width: "9%" }}>{t("networks.cols.driver")}</th>
                      <th scope="col" style={{ width: "17%" }}>{t("networks.cols.subnet")}</th>
                      <th scope="col" style={{ width: "24%" }}>{t("networks.cols.usedBy")}</th>
                      <th scope="col" style={{ width: "11%" }} aria-sort={ariaSort("created")}>
                        {sortHead("created", t("networks.cols.created"))}
                      </th>
                      <th scope="col" style={{ width: "60px" }}>
                        <span className="sr-only">{t("images.cols.actions")}</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {rows.map((n) => {
                      const busy = actions.busy.has(n.id);
                      const use = usersOf(n);
                      const subnets = subnetsOf(n);
                      const names = use.all.map((u) => u.container.name);
                      return (
                        <tr key={n.id} className={busy ? "busy" : undefined} aria-busy={busy || undefined}>
                          <td>
                            <input
                              type="checkbox"
                              aria-label={t("images.select", { name: n.name })}
                              title={n.builtin ? t("networks.builtinNoSelect") : undefined}
                              disabled={n.builtin}
                              checked={picked.has(n.id)}
                              onChange={(e) => toggle([n.id], e.target.checked)}
                            />
                          </td>
                          <th scope="row" className="mono">
                            <span className="name-cell">
                              <button
                                type="button"
                                className="row-link"
                                onClick={() => onOpen(n.id)}
                                title={`${n.name}\n${n.id.slice(0, 12)}`}
                              >
                                {n.name}
                              </button>
                              {n.builtin && (
                                <span className="pill pill-off" title={t("networks.builtinHelp")}>
                                  {t("networks.builtinBadge")}
                                </span>
                              )}
                              {n.internal && (
                                <span className="pill pill-off" title={t("networks.internalHelp")}>
                                  {t("networks.internalBadge")}
                                </span>
                              )}
                              {n.composeProject && (
                                <span className="pill pill-off" title={t("networks.composeHelp")}>
                                  {n.composeProject}
                                </span>
                              )}
                            </span>
                          </th>
                          <td className="mono muted">{n.driver}</td>
                          <td className="mono">
                            {subnets.length > 0 ? (
                              <span className="subnets">
                                {subnets.map((s) => (
                                  <span key={s}>{s}</span>
                                ))}
                              </span>
                            ) : (
                              <span className="faint">—</span>
                            )}
                          </td>
                          <td>
                            {busy ? (
                              <span className="state state-warn">{t("actions.working")}</span>
                            ) : use.all.length > 0 ? (
                              <span
                                className={use.active > 0 ? "ok-text" : undefined}
                                title={use.all
                                  .map((u) => `${u.container.name}${u.link.ip ? ` · ${u.link.ip}` : ""}`)
                                  .join("\n")}
                              >
                                {names.length <= 2 ? names.join(", ") : t("images.usedBy", { count: names.length })}
                                {use.active === 0 && <span className="faint"> · {t("networks.stoppedOnly")}</span>}
                              </span>
                            ) : (
                              <span className="faint">{t("images.unused")}</span>
                            )}
                          </td>
                          <td className="muted">{n.created ? formatRelative(n.created, lang) : "—"}</td>
                          <td>
                            <RowMenu
                              label={t("images.actionsFor", { name: n.name })}
                              disabled={busy}
                              items={[
                                { label: t("actions.details"), onClick: () => onOpen(n.id) },
                                ...(n.driver === "host" || n.driver === "null"
                                  ? []
                                  : [{ label: t("networkDetail.connect"), onClick: () => actions.openConnect(n) }]),
                                ...(n.builtin
                                  ? []
                                  : [
                                      {
                                        label: t("actions.verbs.remove"),
                                        danger: true,
                                        onClick: () => actions.requestRemove([n.id]),
                                      },
                                    ]),
                              ]}
                            />
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            )}
          </section>
        )}
      </div>
      {actions.dialogs}
    </>
  );
}

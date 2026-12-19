import { useQuery } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { ContainerSummary, ServerId, VolumeSummary } from "../api/types";
import { formatBytes, formatRelative } from "../lib/format";
import { shortVolumeName } from "../lib/volumes";
import { Icon } from "./Icon";
import { RowMenu } from "./RowMenu";
import { useVolumeActions } from "./VolumeActions";

type Filter = "all" | "inUse" | "unused" | "anonymous";
const FILTERS: Filter[] = ["all", "inUse", "unused", "anonymous"];
type SortKey = "name" | "size" | "created";

interface Props {
  serverId: ServerId;
  production: boolean;
  containers: ContainerSummary[] | undefined;
  onOpen: (name: string) => void;
}

export function VolumesView({ serverId, production, containers, onOpen }: Props) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({ key: "name", desc: false });
  const [picked, setPicked] = useState<Set<string>>(new Set());

  const volumes = useQuery({
    queryKey: ["volumes", serverId],
    queryFn: () => api.listVolumes(serverId),
    refetchInterval: 60_000,
  });
  // Sizes come from /system/df, which walks every volume: fetched apart,
  // cached, and refreshed on demand.
  const usage = useQuery({
    queryKey: ["volumeUsage", serverId],
    queryFn: () => api.volumeUsage(serverId),
    staleTime: 5 * 60_000,
  });
  const actions = useVolumeActions({
    serverId,
    production,
    volumes: volumes.data,
    usage: usage.data,
    containers,
    onRemoved: () => setPicked(new Set()),
  });

  const list = useMemo(() => volumes.data ?? [], [volumes.data]);
  // The container list is polled more often than sizes: trust it first.
  const usedBy = (v: VolumeSummary) =>
    actions.users.get(v.name)?.all.length ?? (containers ? 0 : (actions.sizes.get(v.name)?.refCount ?? 0));
  const sizeOf = (v: VolumeSummary) => actions.sizes.get(v.name)?.size ?? null;
  const matches = (v: VolumeSummary, f: Filter) =>
    f === "all" || (f === "inUse" ? usedBy(v) > 0 : f === "unused" ? usedBy(v) === 0 : v.anonymous);

  const counts = Object.fromEntries(FILTERS.map((f) => [f, list.filter((v) => matches(v, f)).length])) as Record<
    Filter,
    number
  >;

  const q = query.trim().toLowerCase();
  const dir = sort.desc ? -1 : 1;
  const rows = list
    .filter((v) => matches(v, filter))
    .filter((v) => !q || `${v.name} ${v.driver} ${v.composeProject ?? ""}`.toLowerCase().includes(q))
    .sort((a, b) => {
      switch (sort.key) {
        case "size":
          // Unknown sizes sort last either way.
          if ((sizeOf(a) == null) !== (sizeOf(b) == null)) return sizeOf(a) == null ? 1 : -1;
          return dir * ((sizeOf(a) ?? 0) - (sizeOf(b) ?? 0));
        case "created":
          return dir * (a.created - b.created);
        case "name":
          // Anonymous volumes sort after named ones.
          if (a.anonymous !== b.anonymous) return a.anonymous ? 1 : -1;
          return dir * a.name.localeCompare(b.name);
      }
    });

  // Volumes that went away (removed elsewhere) drop out of the selection.
  const selected = list.filter((v) => picked.has(v.name)).map((v) => v.name);
  const visible = rows.map((v) => v.name);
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

  const total = usage.data?.reduce((n, u) => n + (u.size ?? 0), 0);
  const reclaimable = list
    .filter((v) => usedBy(v) === 0)
    .reduce((n, v) => n + (sizeOf(v) ?? 0), 0);

  return (
    <>
      <div className="toolbar">
        <label className="search">
          <Icon name="search" />
          <span className="sr-only">{t("volumes.filterLabel")}</span>
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("volumes.filterPlaceholder")}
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
              {t(`volumes.chips.${f}`)} {volumes.data ? counts[f] : ""}
            </button>
          ))}
        </div>
        <div className="toolbar-actions">
          <button
            type="button"
            className="btn"
            onClick={actions.openPrune}
            disabled={!volumes.data || actions.pruning}
          >
            {t("volumes.prune")}
          </button>
          <button type="button" className="btn btn-primary" onClick={actions.openCreate}>
            <Icon name="plus" />
            {t("volumes.create")}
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
        {volumes.error ? (
          <div className="empty" role="alert">
            <p className="mono faint">{(volumes.error as unknown as { message?: string }).message}</p>
            <p>
              <button type="button" className="btn" onClick={() => void volumes.refetch()}>
                {t("errors.retry")}
              </button>
            </p>
          </div>
        ) : !volumes.data ? (
          <p className="empty">{t("loading")}</p>
        ) : (
          <section className="group" aria-label={t("tabs.volumes")}>
            <div className="group-head">
              <h2>{t("volumes.listTitle")}</h2>
              <span className="meta">
                {t("volumes.summary", { count: list.length })}
                {usage.data ? (
                  <>
                    {total != null && ` · ${t("volumes.onDisk", { size: formatBytes(total, lang) })}`}
                    {reclaimable > 0 && ` · ${t("volumes.reclaimable", { size: formatBytes(reclaimable, lang) })}`}
                  </>
                ) : usage.isFetching ? (
                  ` · ${t("volumes.measuring")}`
                ) : null}
              </span>
              <button
                type="button"
                className="link small"
                onClick={() => void usage.refetch()}
                disabled={usage.isFetching}
                title={t("volumes.remeasureHelp")}
              >
                {t("volumes.remeasure")}
              </button>
            </div>
            {usage.error && (
              <p className="faint small" role="status">
                {t("volumes.usageFailed", { message: (usage.error as unknown as { message?: string }).message })}
              </p>
            )}
            {rows.length === 0 ? (
              <div className="empty">{list.length === 0 ? t("volumes.none") : t("volumes.empty")}</div>
            ) : (
              <div className="table-wrap">
                <table className="t">
                  <thead>
                    <tr>
                      <th scope="col" style={{ width: "40px" }}>
                        <input
                          type="checkbox"
                          aria-label={t("volumes.selectAll")}
                          checked={pickedHere > 0 && pickedHere === visible.length}
                          ref={(el) => {
                            if (el) el.indeterminate = pickedHere > 0 && pickedHere < visible.length;
                          }}
                          onChange={(e) => toggle(visible, e.target.checked)}
                        />
                      </th>
                      <th scope="col" aria-sort={ariaSort("name")}>
                        {sortHead("name", t("volumes.cols.name"))}
                      </th>
                      <th scope="col" style={{ width: "74px" }}>{t("volumes.cols.driver")}</th>
                      <th scope="col" style={{ width: "22%" }}>{t("volumes.cols.usedBy")}</th>
                      <th scope="col" style={{ width: "84px" }} aria-sort={ariaSort("size")}>
                        {sortHead("size", t("volumes.cols.size"))}
                      </th>
                      <th scope="col" style={{ width: "92px" }} aria-sort={ariaSort("created")}>
                        {sortHead("created", t("volumes.cols.created"))}
                      </th>
                      <th scope="col" style={{ width: "44px" }}>
                        <span className="sr-only">{t("images.cols.actions")}</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {rows.map((v) => {
                      const busy = actions.busy.has(v.name);
                      const label = shortVolumeName(v.name);
                      const use = actions.users.get(v.name);
                      const n = usedBy(v);
                      const size = sizeOf(v);
                      return (
                        <tr key={v.name} className={busy ? "busy" : undefined} aria-busy={busy || undefined}>
                          <td>
                            <input
                              type="checkbox"
                              aria-label={t("images.select", { name: label })}
                              checked={picked.has(v.name)}
                              onChange={(e) => toggle([v.name], e.target.checked)}
                            />
                          </td>
                          <th scope="row" className="mono">
                            <span className="name-cell">
                              <button
                                type="button"
                                className="row-link"
                                onClick={() => onOpen(v.name)}
                                title={v.name}
                              >
                                {label}
                              </button>
                              {v.anonymous && <span className="pill pill-off">{t("volumes.anonymousBadge")}</span>}
                              {v.composeProject && (
                                <span className="pill pill-off" title={t("volumes.composeHelp")}>
                                  {v.composeProject}
                                </span>
                              )}
                            </span>
                          </th>
                          <td className="mono muted">{v.driver}</td>
                          <td>
                            {busy ? (
                              <span className="state state-warn">{t("actions.working")}</span>
                            ) : n > 0 ? (
                              <span
                                className={use && use.running > 0 ? "ok-text" : undefined}
                                title={use?.all.map((x) => `${x.container.name} → ${x.mount.destination}`).join("\n")}
                              >
                                {use && use.all.length <= 2
                                  ? use.all.map((x) => x.container.name).join(", ")
                                  : t("images.usedBy", { count: n })}
                              </span>
                            ) : (
                              <span className="faint">{t("images.unused")}</span>
                            )}
                          </td>
                          <td className="num">
                            {size != null ? (
                              formatBytes(size, lang)
                            ) : usage.isFetching ? (
                              <span className="faint">…</span>
                            ) : (
                              <span className="faint">—</span>
                            )}
                          </td>
                          <td className="muted">{v.created ? formatRelative(v.created, lang) : "—"}</td>
                          <td>
                            <RowMenu
                              label={t("images.actionsFor", { name: label })}
                              disabled={busy}
                              items={[
                                { label: t("actions.details"), onClick: () => onOpen(v.name) },
                                {
                                  label: t("actions.verbs.remove"),
                                  danger: true,
                                  onClick: () => actions.requestRemove([v.name]),
                                },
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

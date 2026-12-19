import { useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { ContainerSummary, ImageSummary, ServerId } from "../api/types";
import { formatBytes, formatRelative } from "../lib/format";
import { type ImageRow, imageRows, isDangling, shortImageId } from "../lib/images";
import { type ImageTarget, useImageActions } from "./ImageActions";
import { Icon } from "./Icon";

type Filter = "all" | "inUse" | "unused" | "dangling";
const FILTERS: Filter[] = ["all", "inUse", "unused", "dangling"];
type SortKey = "repository" | "size" | "created";

const usedBy = (i: ImageSummary) => i.containers ?? 0;

function matches(i: ImageSummary, f: Filter) {
  switch (f) {
    case "all":
      return true;
    case "inUse":
      return usedBy(i) > 0;
    case "unused":
      return usedBy(i) === 0;
    case "dangling":
      return isDangling(i);
  }
}

export function targetOf(row: ImageRow): ImageTarget {
  return {
    ref: row.ref,
    label: row.tag != null || row.repository ? row.ref : `<none> ${shortImageId(row.image.id)}`,
    imageId: row.image.id,
  };
}

interface Props {
  serverId: ServerId;
  production: boolean;
  containers: ContainerSummary[] | undefined;
  onOpen: (imageId: string) => void;
}

export function ImagesView({ serverId, production, containers, onOpen }: Props) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({ key: "created", desc: true });
  const [picked, setPicked] = useState<Set<string>>(new Set());

  const images = useQuery({
    queryKey: ["images", serverId],
    queryFn: () => api.listImages(serverId),
    refetchInterval: 60_000,
  });
  // Same query as the Overview: /system/df is slow, so it is cached.
  const disk = useQuery({
    queryKey: ["diskUsage", serverId],
    queryFn: () => api.diskUsage(serverId),
    staleTime: 5 * 60_000,
  });
  const actions = useImageActions({
    serverId,
    production,
    images: images.data,
    containers,
    onRemoved: () => setPicked(new Set()),
  });

  const list = useMemo(() => images.data ?? [], [images.data]);
  const counts = useMemo(
    () => Object.fromEntries(FILTERS.map((f) => [f, list.filter((i) => matches(i, f)).length])),
    [list],
  ) as Record<Filter, number>;

  const rows = useMemo(() => {
    const q = query.trim().toLowerCase();
    const out = imageRows(list.filter((i) => matches(i, filter))).filter(
      (r) => !q || `${r.ref} ${r.image.id.slice(7)}`.toLowerCase().includes(q),
    );
    const dir = sort.desc ? -1 : 1;
    return out.sort((a, b) => {
      switch (sort.key) {
        case "size":
          return dir * (a.image.size - b.image.size);
        case "created":
          return dir * (a.image.created - b.image.created);
        case "repository":
          // Untagged images sort last either way.
          if (!a.repository !== !b.repository) return a.repository ? -1 : 1;
          return dir * a.ref.localeCompare(b.ref);
      }
    });
  }, [list, filter, query, sort]);

  const allRows = useMemo(() => imageRows(list), [list]);
  // Rows that went away (removed elsewhere) drop out of the selection.
  const selected = allRows.filter((r) => picked.has(r.key));
  const visibleKeys = rows.map((r) => r.key);
  const pickedHere = visibleKeys.filter((k) => picked.has(k)).length;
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
    setSort((s) => (s.key === key ? { key, desc: !s.desc } : { key, desc: key !== "repository" }));
  const ariaSort = (key: SortKey) =>
    sort.key === key ? (sort.desc ? "descending" : "ascending") : undefined;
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
          <span className="sr-only">{t("images.filterLabel")}</span>
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("images.filterPlaceholder")}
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
              {t(`images.chips.${f}`)} {images.data ? counts[f] : ""}
            </button>
          ))}
        </div>
        <div className="toolbar-actions">
          <button
            type="button"
            className="btn"
            onClick={actions.openPrune}
            disabled={!images.data || actions.pruning}
          >
            {t("images.prune")}
          </button>
          <button type="button" className="btn btn-primary" onClick={() => actions.openPull()}>
            <Icon name="plus" />
            {t("images.pull")}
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
            onClick={() => actions.requestRemove(selected.map(targetOf))}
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
        {images.error ? (
          <div className="empty" role="alert">
            <p className="mono faint">{(images.error as unknown as { message?: string }).message}</p>
            <p>
              <button type="button" className="btn" onClick={() => void images.refetch()}>
                {t("errors.retry")}
              </button>
            </p>
          </div>
        ) : !images.data ? (
          <p className="empty">{t("loading")}</p>
        ) : (
          <section className="group" aria-label={t("tabs.images")}>
            <div className="group-head">
              <h2>{t("images.listTitle")}</h2>
              <span className="meta">
                {t("images.summary", { count: list.length })}
                {disk.data && (
                  <>
                    {" · "}
                    {t("images.onDisk", { size: formatBytes(disk.data.images.size, lang) })}
                    {disk.data.images.reclaimable > 0 &&
                      ` · ${t("images.reclaimable", { size: formatBytes(disk.data.images.reclaimable, lang) })}`}
                  </>
                )}
              </span>
            </div>
            {rows.length === 0 ? (
              <div className="empty">{list.length === 0 ? t("images.none") : t("images.empty")}</div>
            ) : (
              <div className="table-wrap">
                <table className="t">
                  <thead>
                    <tr>
                      <th scope="col" style={{ width: "40px" }}>
                        <input
                          type="checkbox"
                          aria-label={t("images.selectAll")}
                          checked={pickedHere > 0 && pickedHere === visibleKeys.length}
                          ref={(el) => {
                            if (el) el.indeterminate = pickedHere > 0 && pickedHere < visibleKeys.length;
                          }}
                          onChange={(e) => toggle(visibleKeys, e.target.checked)}
                        />
                      </th>
                      <th scope="col" style={{ width: "30%" }} aria-sort={ariaSort("repository")}>
                        {sortHead("repository", t("images.cols.repository"))}
                      </th>
                      <th scope="col" style={{ width: "13%" }}>{t("images.cols.tag")}</th>
                      <th scope="col" style={{ width: "14%" }}>{t("images.cols.id")}</th>
                      <th scope="col" style={{ width: "14%" }}>{t("images.cols.usedBy")}</th>
                      <th scope="col" style={{ width: "11%" }} aria-sort={ariaSort("size")}>
                        {sortHead("size", t("images.cols.size"))}
                      </th>
                      <th scope="col" style={{ width: "12%" }} aria-sort={ariaSort("created")}>
                        {sortHead("created", t("images.cols.created"))}
                      </th>
                      <th scope="col" style={{ width: "60px" }}>
                        <span className="sr-only">{t("images.cols.actions")}</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {rows.map((r) => {
                      const busy = actions.busy.has(r.ref);
                      const target = targetOf(r);
                      const use = actions.users.get(r.image.id);
                      const n = usedBy(r.image);
                      return (
                        <tr key={r.key} className={busy ? "busy" : undefined} aria-busy={busy || undefined}>
                          <td>
                            <input
                              type="checkbox"
                              aria-label={t("images.select", { name: target.label })}
                              checked={picked.has(r.key)}
                              onChange={(e) => toggle([r.key], e.target.checked)}
                            />
                          </td>
                          <th scope="row" className="mono">
                            <button
                              type="button"
                              className="row-link"
                              onClick={() => onOpen(r.image.id)}
                              title={r.repository ?? undefined}
                            >
                              {r.repository ?? <span className="faint">&lt;none&gt;</span>}
                            </button>
                          </th>
                          <td className="mono">
                            {r.tag ?? <span className="faint">&lt;none&gt;</span>}
                          </td>
                          <td className="mono muted">{shortImageId(r.image.id)}</td>
                          <td>
                            {busy ? (
                              <span className="state state-warn">{t("actions.working")}</span>
                            ) : isDangling(r.image) && n === 0 ? (
                              <span className="pill pill-warn">{t("images.danglingBadge")}</span>
                            ) : n > 0 ? (
                              <span
                                title={use?.all.map((c) => c.name).join(", ")}
                                className={use && use.busy > 0 ? "ok-text" : undefined}
                              >
                                {t("images.usedBy", { count: n })}
                              </span>
                            ) : (
                              <span className="faint">{t("images.unused")}</span>
                            )}
                          </td>
                          <td className="num">{formatBytes(r.image.size, lang)}</td>
                          <td className="muted">{formatRelative(r.image.created, lang)}</td>
                          <td>
                            <RowMenu
                              label={t("images.actionsFor", { name: target.label })}
                              disabled={busy}
                              items={[
                                { label: t("actions.details"), onClick: () => onOpen(r.image.id) },
                                ...(r.tag != null
                                  ? [{ label: t("images.repull"), onClick: () => actions.repull(r.ref) }]
                                  : []),
                                {
                                  label: t("actions.verbs.remove"),
                                  danger: true,
                                  onClick: () => actions.requestRemove([target]),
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

interface MenuItem {
  label: string;
  danger?: boolean;
  onClick: () => void;
}

/** A "⋯" menu, fixed-positioned so a scrolling table cannot clip it. */
export function RowMenu({ label, items, disabled }: { label: string; items: MenuItem[]; disabled?: boolean }) {
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<React.CSSProperties>({});
  const wrap = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);

  const toggle = () => {
    if (open) return setOpen(false);
    const r = button.current!.getBoundingClientRect();
    const right = window.innerWidth - r.right;
    const room = window.innerHeight - r.bottom;
    const needed = items.length * 36 + 16;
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
    const onScroll = (e: Event) => {
      const t = e.target;
      if (t === document || (t instanceof Node && t.contains(button.current))) setOpen(false);
    };
    const dismiss = () => setOpen(false);
    document.addEventListener("mousedown", close);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", dismiss);
    wrap.current?.querySelector<HTMLButtonElement>('[role="menuitem"]')?.focus();
    return () => {
      document.removeEventListener("mousedown", close);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", dismiss);
    };
  }, [open]);

  return (
    <div
      className="menu-wrap"
      ref={wrap}
      onKeyDown={(e) => {
        if (e.key === "Escape" && open) {
          e.stopPropagation();
          setOpen(false);
          button.current?.focus();
        }
        if (open && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
          e.preventDefault();
          const els = [...(wrap.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]') ?? [])];
          const i = els.indexOf(document.activeElement as HTMLButtonElement);
          const next = e.key === "ArrowDown" ? (i + 1) % els.length : (i - 1 + els.length) % els.length;
          els[next]?.focus();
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
          {items.map((item) => (
            <button
              key={item.label}
              type="button"
              role="menuitem"
              className={item.danger ? "danger-item" : undefined}
              onClick={() => {
                setOpen(false);
                item.onClick();
              }}
            >
              {item.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

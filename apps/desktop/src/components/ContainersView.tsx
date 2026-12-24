import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import type { ContainerGroup, ContainerSummary, ServerId } from "../api/types";
import { formatBytes, formatPercent, formatPort, formatRelative } from "../lib/format";
import { ActionMenu, type Verb, useContainerActions } from "./ContainerActions";
import { Icon } from "./Icon";
import { ContainerStateBadge } from "./Status";

type Filter = "all" | "running" | "stopped" | "error";
const FILTERS: Filter[] = ["all", "running", "stopped", "error"];

/** Dead, restarting, or exited with a non-zero code: the "Lỗi" filter. */
export function isError(c: ContainerSummary) {
  return (
    c.state === "dead" ||
    c.state === "restarting" ||
    (c.state === "exited" && c.exitCode != null && c.exitCode !== 0)
  );
}

function matches(c: ContainerSummary, filter: Filter) {
  switch (filter) {
    case "all":
      return true;
    case "running":
      return c.state === "running";
    case "stopped":
      return c.state !== "running";
    case "error":
      return isError(c);
  }
}

function matchesQuery(c: ContainerSummary, q: string) {
  if (!q) return true;
  const hay = [c.name, c.image, c.compose?.service ?? "", ...c.ports.map(formatPort)]
    .join(" ")
    .toLowerCase();
  return hay.includes(q.toLowerCase());
}

const HOT_CPU = 30;

const BULK: Verb[] = ["start", "stop", "restart", "remove"];

interface Props {
  serverId: ServerId;
  production: boolean;
  groups: ContainerGroup[];
  onOpen: (containerId: string) => void;
  /** Opens a shell in a container. */
  onExec: (c: ContainerSummary) => void;
  onExecWith: (c: ContainerSummary) => void;
  /** No room for another terminal on this server. */
  terminalsFull: boolean;
  /** Opens a Compose project's page. */
  onOpenStack: (project: string) => void;
}

export function ContainersView({ serverId, production, groups, onOpen, onExec, onExecWith, terminalsFull, onOpenStack }: Props) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [grouped, setGrouped] = useState(true);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const actions = useContainerActions(serverId, production, (verb, failed) => {
    if (verb === "remove") {
      const failedNames = new Set(failed.map((f) => f.name));
      setPicked((prev) => new Set([...prev].filter((id) => {
        const c = all.find((x) => x.id === id);
        return c != null && failedNames.has(c.name);
      })));
    }
  });

  const all = useMemo(() => groups.flatMap((g) => g.containers), [groups]);
  const counts = useMemo(
    () => Object.fromEntries(FILTERS.map((f) => [f, all.filter((c) => matches(c, f)).length])),
    [all],
  ) as Record<Filter, number>;

  const visible = (cs: ContainerSummary[]) =>
    cs.filter((c) => matches(c, filter) && matchesQuery(c, query.trim()));

  // Containers that went away (removed elsewhere) drop out of the selection.
  const selected = all.filter((c) => picked.has(c.id));
  const toggle = (ids: string[], on: boolean) =>
    setPicked((prev) => {
      const next = new Set(prev);
      for (const id of ids) {
        if (on) next.add(id);
        else next.delete(id);
      }
      return next;
    });
  const runBulk = (verb: Verb) => {
    actions.request(verb, selected);
  };

  const shown: ContainerGroup[] = grouped
    ? groups
        .map((g) => ({ ...g, containers: visible(g.containers) }))
        .filter((g) => g.containers.length > 0)
    : [
        {
          project: null,
          workingDir: null,
          configFiles: [],
          running: all.filter((c) => c.state === "running").length,
          containers: visible([...all].sort((a, b) => a.name.localeCompare(b.name))),
        },
      ].filter((g) => g.containers.length > 0);

  return (
    <>
      <div className="toolbar">
        <label className="search">
          <Icon name="search" />
          <span className="sr-only">{t("containers.filterLabel")}</span>
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("containers.filterPlaceholder")}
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
              {t(`containers.chips.${f}`)} {counts[f]}
            </button>
          ))}
        </div>
        <label className="check">
          <input type="checkbox" checked={grouped} onChange={(e) => setGrouped(e.target.checked)} />
          {t("containers.groupByCompose")}
        </label>
      </div>

      {selected.length > 0 && (
        <div className="bulk-bar" role="region" aria-label={t("containers.bulkLabel")}>
          <strong>{t("containers.selected", { count: selected.length })}</strong>
          {BULK.map((v) => (
            <button
              key={v}
              type="button"
              className={v === "remove" ? "btn btn-sm btn-ghost-danger" : "btn btn-sm"}
              disabled={actions.running}
              onClick={() => runBulk(v)}
            >
              {t(`actions.verbs.${v}`)}
            </button>
          ))}
          <button type="button" className="link" onClick={() => setPicked(new Set())}>
            {t("containers.clearSelection")}
          </button>
        </div>
      )}
      {actions.failureBanner}

      <div className="groups">
        {shown.length === 0 && <div className="empty">{t("containers.empty")}</div>}
        {shown.map((g) => (
          <Group
            key={g.project ?? "__standalone"}
            group={g}
            total={groups.find((x) => x.project === g.project)?.containers.length ?? 0}
            title={g.project ?? (grouped ? t("containers.standalone") : t("containers.allContainers"))}
            picked={picked}
            busy={actions.busy}
            onToggle={toggle}
            onAction={(verb, c) => actions.request(verb, [c])}
            onOpen={onOpen}
            onExec={onExec}
            onExecWith={onExecWith}
            terminalsFull={terminalsFull}
            onOpenStack={onOpenStack}
          />
        ))}
      </div>
      {actions.dialog}
    </>
  );
}

interface GroupProps {
  group: ContainerGroup;
  total: number;
  title: string;
  picked: Set<string>;
  busy: Set<string>;
  onToggle: (ids: string[], on: boolean) => void;
  onAction: (verb: Verb, c: ContainerSummary) => void;
  onOpen: (id: string) => void;
  onExec: (c: ContainerSummary) => void;
  onExecWith: (c: ContainerSummary) => void;
  terminalsFull: boolean;
  onOpenStack: (project: string) => void;
}

function Group({
  group,
  total,
  title,
  picked,
  busy,
  onToggle,
  onAction,
  onOpen,
  onExec,
  onExecWith,
  terminalsFull,
  onOpenStack,
}: GroupProps) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const ids = group.containers.map((c) => c.id);
  const pickedHere = ids.filter((id) => picked.has(id)).length;

  return (
    <section className="group" aria-label={title}>
      <div className="group-head">
        <h2>{title}</h2>
        <span className="meta">
          {group.project
            ? t("containers.groupMeta", {
                dir: group.workingDir ?? "?",
                running: group.running,
                total,
              })
            : t("containers.count", { count: group.containers.length })}
        </span>
        {group.project && (
          <button className="link" type="button" onClick={() => onOpenStack(group.project!)}>
            {t("containers.openStack")}
          </button>
        )}
      </div>
      <div className="table-wrap">
        <table className="t">
          <thead>
            <tr>
              <th scope="col" style={{ width: "36px" }}>
                <input
                  type="checkbox"
                  aria-label={t("containers.selectAllIn", { group: title })}
                  checked={pickedHere > 0 && pickedHere === ids.length}
                  ref={(el) => {
                    if (el) el.indeterminate = pickedHere > 0 && pickedHere < ids.length;
                  }}
                  onChange={(e) => onToggle(ids, e.target.checked)}
                />
              </th>
              <th scope="col" style={{ width: "20%" }}>{t("containers.cols.name")}</th>
              <th scope="col" style={{ width: "108px" }}>{t("containers.cols.status")}</th>
              <th scope="col">{t("containers.cols.image")}</th>
              <th scope="col" style={{ width: "86px" }}>{t("containers.cols.ports")}</th>
              <th scope="col" style={{ width: "62px" }}>{t("containers.cols.cpu")}</th>
              <th scope="col" style={{ width: "74px" }}>{t("containers.cols.ram")}</th>
              <th scope="col" style={{ width: "92px" }}>{t("containers.cols.created")}</th>
              <th scope="col" style={{ width: "40px" }}>
                <span className="sr-only">{t("containers.cols.actions")}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {group.containers.map((c) => (
              <tr key={c.id} aria-busy={busy.has(c.id) || undefined} className={busy.has(c.id) ? "busy" : undefined}>
                <td>
                  <input
                    type="checkbox"
                    aria-label={t("containers.select", { name: c.name })}
                    checked={picked.has(c.id)}
                    onChange={(e) => onToggle([c.id], e.target.checked)}
                  />
                </td>
                <th scope="row">
                  <button type="button" className="row-link" onClick={() => onOpen(c.id)} title={c.name}>
                    {c.name}
                  </button>
                </th>
                <td>
                  {busy.has(c.id) ? (
                    <span className="state state-warn">{t("actions.working")}</span>
                  ) : (
                    <ContainerStateBadge state={c.state} exitCode={c.exitCode} />
                  )}
                </td>
                <td className="mono" style={{ color: "var(--text-2)" }} title={c.image}>
                  {c.image}
                </td>
                <td className="mono" title={c.ports.length ? c.ports.map(formatPort).join(", ") : undefined}>
                  {c.ports.length ? c.ports.map(formatPort).join(", ") : <span className="faint">—</span>}
                </td>
                <td className={`num${c.stats && c.stats.cpuPercent >= HOT_CPU ? " hot" : ""}`}>
                  {c.stats ? formatPercent(c.stats.cpuPercent, lang) : <span className="faint">—</span>}
                </td>
                <td className="num">
                  {c.stats ? formatBytes(c.stats.memUsedBytes, lang) : <span className="faint">—</span>}
                </td>
                <td className="muted">{formatRelative(c.created, lang)}</td>
                <td>
                  <ActionMenu
                    target={c}
                    disabled={busy.has(c.id)}
                    label={t("containers.actionsFor", { name: c.name })}
                    onOpen={() => onOpen(c.id)}
                    onExec={() => onExec(c)}
                    onExecWith={() => onExecWith(c)}
                    terminalsFull={terminalsFull}
                    onAction={(verb) => onAction(verb, c)}
                  />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import type { ContainerGroup, ContainerSummary } from "../api/types";
import { formatBytes, formatPercent, formatPort, formatRelative } from "../lib/format";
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

export function ContainersView({ groups }: { groups: ContainerGroup[] }) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [grouped, setGrouped] = useState(true);

  const all = useMemo(() => groups.flatMap((g) => g.containers), [groups]);
  const counts = useMemo(
    () => Object.fromEntries(FILTERS.map((f) => [f, all.filter((c) => matches(c, f)).length])),
    [all],
  ) as Record<Filter, number>;

  const visible = (cs: ContainerSummary[]) =>
    cs.filter((c) => matches(c, filter) && matchesQuery(c, query.trim()));

  const shown: ContainerGroup[] = grouped
    ? groups
        .map((g) => ({ ...g, containers: visible(g.containers) }))
        .filter((g) => g.containers.length > 0)
    : [
        {
          project: null,
          workingDir: null,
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

      <div className="groups">
        {shown.length === 0 && <div className="empty">{t("containers.empty")}</div>}
        {shown.map((g) => (
          <Group
            key={g.project ?? "__standalone"}
            group={g}
            total={groups.find((x) => x.project === g.project)?.containers.length ?? 0}
            title={g.project ?? (grouped ? t("containers.standalone") : t("containers.allContainers"))}
          />
        ))}
      </div>
    </>
  );
}

function Group({ group, total, title }: { group: ContainerGroup; total: number; title: string }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";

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
          <button className="link" type="button">
            {t("containers.openStack")}
          </button>
        )}
      </div>
      <div className="table-wrap">
        <table className="t">
          <thead>
            <tr>
              <th scope="col" style={{ width: "40px" }}>
                <input type="checkbox" aria-label={t("containers.selectAll")} />
              </th>
              <th scope="col" style={{ width: "22%" }}>{t("containers.cols.name")}</th>
              <th scope="col" style={{ width: "14%" }}>{t("containers.cols.status")}</th>
              <th scope="col" style={{ width: "19%" }}>{t("containers.cols.image")}</th>
              <th scope="col" style={{ width: "11%" }}>{t("containers.cols.ports")}</th>
              <th scope="col" style={{ width: "9%" }}>{t("containers.cols.cpu")}</th>
              <th scope="col" style={{ width: "10%" }}>{t("containers.cols.ram")}</th>
              <th scope="col" style={{ width: "10%" }}>{t("containers.cols.created")}</th>
              <th scope="col" style={{ width: "48px" }}>
                <span className="sr-only">{t("containers.cols.actions")}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {group.containers.map((c) => (
              <tr key={c.id}>
                <td>
                  <input type="checkbox" aria-label={t("containers.select", { name: c.name })} />
                </td>
                <th scope="row">{c.name}</th>
                <td>
                  <ContainerStateBadge state={c.state} exitCode={c.exitCode} />
                </td>
                <td className="mono" style={{ color: "var(--text-2)" }} title={c.image}>
                  {c.image}
                </td>
                <td className="mono">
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
                  <button
                    type="button"
                    className="btn btn-icon"
                    aria-label={t("containers.actionsFor", { name: c.name })}
                  >
                    <Icon name="more" size={16} />
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

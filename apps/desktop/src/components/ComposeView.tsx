import { useState } from "react";
import { useTranslation } from "react-i18next";

import type { ComposeProject, ContainerSummary, ServerId } from "../api/types";
import { byService, shortPath, summarize, type StackSummary } from "../lib/compose";
import { COMPOSE_ACTIONS, useComposeActions } from "./ComposeActions";
import { Icon } from "./Icon";
import { RowMenu } from "./ImagesView";

/** A Compose project on the server, with the containers it has now. */
export interface Stack {
  name: string;
  /** null when the labels lack the project directory (very old Compose). */
  project: ComposeProject | null;
  containers: ContainerSummary[];
}

type Filter = "all" | "running" | "attention" | "stopped";
const FILTERS: Filter[] = ["all", "running", "attention", "stopped"];

const matches = (f: Filter, s: StackSummary) =>
  f === "all" ||
  (f === "running" && s.health === "running" && s.failing.length === 0) ||
  (f === "attention" && (s.failing.length > 0 || s.health === "partial")) ||
  (f === "stopped" && (s.health === "stopped" || s.health === "empty"));

export function HealthPill({ summary }: { summary: StackSummary }) {
  const { t } = useTranslation();
  const tone =
    summary.health === "empty" || summary.health === "stopped"
      ? "off"
      : summary.health === "running" && summary.failing.length === 0
        ? "ok"
        : "warn";
  return (
    <span className={`pill pill-${tone}`}>
      <span aria-hidden="true" className={`dot dot-${tone}`} />
      {summary.health === "empty"
        ? t("compose.health.empty")
        : t("compose.health.count", { running: summary.running, total: summary.total })}
    </span>
  );
}

export function ComposeView({
  serverId,
  production,
  stacks,
  onOpen,
}: {
  serverId: ServerId;
  production: boolean;
  stacks: Stack[];
  onOpen: (name: string) => void;
}) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const actions = useComposeActions({ serverId, production, onOpenOutput: (p) => onOpen(p.name) });

  const rows = stacks.map((s) => ({ ...s, summary: summarize(s.containers) }));
  const counts = Object.fromEntries(
    FILTERS.map((f) => [f, rows.filter((r) => matches(f, r.summary)).length]),
  ) as Record<Filter, number>;
  const q = query.trim().toLowerCase();
  const shown = rows.filter(
    (r) =>
      matches(filter, r.summary) &&
      (!q ||
        [r.name, r.project?.workingDir ?? "", ...r.containers.map((c) => c.compose?.service ?? c.name)]
          .join(" ")
          .toLowerCase()
          .includes(q)),
  );

  return (
    <>
      <div className="toolbar">
        <label className="search">
          <Icon name="search" />
          <span className="sr-only">{t("compose.filterLabel")}</span>
          <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("compose.filterPlaceholder")} />
        </label>
        <div className="chips">
          {FILTERS.map((f) => (
            <button key={f} type="button" className="chip" aria-pressed={filter === f} onClick={() => setFilter(f)}>
              {t(`compose.chips.${f}`)} {counts[f]}
            </button>
          ))}
        </div>
      </div>
      <div className="banners">{actions.banners}</div>

      <div className="groups">
        <section className="group" aria-label={t("tabs.compose")}>
          <div className="group-head">
            <h2>{t("compose.listTitle")}</h2>
            <span className="meta">{t("compose.summary", { count: rows.length })}</span>
          </div>
          {shown.length === 0 ? (
            <div className="empty">
              {rows.length === 0 ? (
                <>
                  <p>{t("compose.none")}</p>
                  <p className="faint small">{t("compose.noneHelp")}</p>
                </>
              ) : (
                t("compose.empty")
              )}
            </div>
          ) : (
            <div className="table-wrap">
              <table className="t t-fit">
                <thead>
                  <tr>
                    <th scope="col" style={{ width: "18%" }}>{t("compose.cols.name")}</th>
                    <th scope="col" style={{ width: "150px" }}>{t("compose.cols.status")}</th>
                    <th scope="col">{t("compose.cols.services")}</th>
                    <th scope="col" style={{ width: "26%" }}>{t("compose.cols.files")}</th>
                    <th scope="col" style={{ width: "60px" }}>
                      <span className="sr-only">{t("images.cols.actions")}</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {shown.map((r) => {
                    const busy = actions.runningAction(r.name);
                    const services = byService(r.containers);
                    return (
                      <tr key={r.name} className={busy ? "busy" : undefined} aria-busy={busy != null || undefined}>
                        <th scope="row" className="mono">
                          <button type="button" className="row-link" onClick={() => onOpen(r.name)}>
                            {r.name}
                          </button>
                        </th>
                        <td>
                          {busy ? (
                            <span className="muted">
                              <span className="spinner" aria-hidden="true" /> {t(`compose.verbs.${busy}`)}…
                            </span>
                          ) : (
                            <HealthPill summary={r.summary} />
                          )}
                        </td>
                        <td>
                          {services.length === 0 ? (
                            <span className="faint">—</span>
                          ) : (
                            <span className="svc-list">
                              {services.map(([svc, cs]) => {
                                const bad = cs.some((c) => r.summary.failing.includes(c));
                                const up = cs.some((c) => c.state === "running");
                                return (
                                  <span
                                    key={svc}
                                    className={`svc-chip ${bad ? "svc-bad" : up ? "svc-up" : "svc-off"}`}
                                    title={cs.map((c) => `${c.name}: ${c.status}`).join("\n")}
                                  >
                                    {svc}
                                    {cs.length > 1 && <span className="faint"> ×{cs.length}</span>}
                                  </span>
                                );
                              })}
                            </span>
                          )}
                        </td>
                        <td className="mono small">
                          {r.project ? (
                            <span className="path-cell" title={[r.project.workingDir, ...r.project.configFiles].join("\n")}>
                              <span className="muted">{r.project.workingDir}</span>
                              <span className="faint">
                                {r.project.configFiles.map((f) => shortPath(f, r.project!.workingDir)).join(", ") ||
                                  t("compose.defaultFile")}
                              </span>
                            </span>
                          ) : (
                            <span className="faint">{t("compose.noDir")}</span>
                          )}
                        </td>
                        <td>
                          <RowMenu
                            label={t("images.actionsFor", { name: r.name })}
                            disabled={busy != null}
                            items={[
                              { label: t("actions.details"), onClick: () => onOpen(r.name) },
                              ...(r.project
                                ? COMPOSE_ACTIONS.map((a) => ({
                                    label: t(`compose.verbs.${a}`),
                                    danger: a === "down",
                                    onClick: () => actions.request(r.project!, a),
                                  }))
                                : []),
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
      </div>
      {actions.dialogs}
    </>
  );
}

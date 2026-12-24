import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, ContainerDetail, ServerId } from "../api/types";
import { formatBytes, formatPort, formatRelative } from "../lib/format";
import { onTabListKeyDown } from "../lib/tablist";
import { FilesTab, type FilesPlace } from "./ContainerFiles";
import { ActionMenu, type Verb, useContainerActions } from "./ContainerActions";
import { LineChart, type StatPoint, useStatFormat, useStatsHistory } from "./ContainerStats";
import { Icon } from "./Icon";
import { LogsPanel } from "./LogsPanel";
import { ContainerStateBadge } from "./Status";

const TABS = ["logs", "stats", "inspect", "env", "mounts", "files"] as const;
type DetailTab = (typeof TABS)[number];

interface Props {
  serverId: ServerId;
  serverName: string;
  production: boolean;
  containerId: string;
  /** Opens a shell in the container. */
  onExec: (c: { id: string; name: string }) => void;
  /** Asks for the shell and user first. */
  onExecWith: (c: { id: string; name: string }) => void;
  /** No room for another terminal on this server. */
  terminalsFull: boolean;
  onOpenOverview: () => void;
  onBack: () => void;
  onOpenStack?: (project: string) => void;
  onOpenVolume?: (name: string) => void;
  onOpenNetwork?: (name: string) => void;
}

export function ContainerDetailView({
  serverId,
  serverName,
  production,
  containerId,
  onExec,
  onExecWith,
  terminalsFull,
  onOpenOverview,
  onBack,
  onOpenStack,
  onOpenVolume,
  onOpenNetwork,
}: Props) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const [tab, setTab] = useState<DetailTab>("logs");
  const [files, setFiles] = useState<FilesPlace | null>(null);
  // Removing the container from its own page goes back to the list.
  const actions = useContainerActions(serverId, production, (verb, failed) => {
    if (verb === "remove" && failed.length === 0) onBack();
  });

  const detail = useQuery({
    queryKey: ["container", serverId, containerId],
    queryFn: () => api.inspectContainer(serverId, containerId),
    refetchInterval: 10_000,
    retry: (n, e) => (e as unknown as CommandError).code !== "dockerNotFound" && n < 2,
  });
  const d = detail.data;
  const running = d?.state === "running";
  const stats = useStatsHistory(serverId, containerId, running && (tab === "logs" || tab === "stats"));

  const err = detail.error as unknown as CommandError | null;
  if (err && !d) {
    return (
      <div className="empty" role="alert">
        <h2>{err.code === "dockerNotFound" ? t("detail.goneTitle") : t("detail.errorTitle")}</h2>
        <p className="mono faint">{err.message}</p>
        <p className="empty-actions">
          <button type="button" className="btn" onClick={onBack}>
            {t("detail.back")}
          </button>
          {err.code !== "dockerNotFound" && (
            <button type="button" className="btn btn-primary" onClick={() => void detail.refetch()}>
              {t("errors.retry")}
            </button>
          )}
        </p>
      </div>
    );
  }
  if (!d) return <p className="empty">{t("loading")}</p>;

  const busy = actions.busy.has(d.id);
  const act = (verb: Verb) => {
    actions.request(verb, [d]);
  };
  const gone = err?.code === "dockerNotFound";

  const sub = [d.image, d.id.slice(0, 12), t("detail.restartPolicy", { policy: d.restartPolicy })];
  if (d.health) sub.push(t(`detail.health.${d.health}`, { defaultValue: d.health }));

  return (
    <div className={tab === "logs" ? "detail fill" : "detail"}>
      <nav className="crumbs" aria-label={t("detail.breadcrumb")}>
        <button type="button" className="link" onClick={onOpenOverview}>
          {serverName}
        </button>
        {production && <span className="tag-prod">{t("server.production")}</span>}
        <span aria-hidden="true">/</span>
        <button type="button" className="link" onClick={onBack}>
          {t("tabs.containers")}
        </button>
        <span aria-hidden="true">/</span>
        {d.compose && (
          <>
            {onOpenStack ? (
              <button type="button" className="link" onClick={() => onOpenStack(d.compose!.project)}>
                {d.compose.project}
              </button>
            ) : (
              <span>{d.compose.project}</span>
            )}
            <span aria-hidden="true">/</span>
          </>
        )}
        <span aria-current="page">{d.name}</span>
      </nav>

      <header className="server-header detail-head">
        <div className="title">
          <div className="title-row">
            <h1>{d.name}</h1>
            {busy ? (
              <span className="state state-warn">{t("actions.working")}</span>
            ) : (
              <ContainerStateBadge state={d.state} exitCode={d.exitCode} />
            )}
            {running && d.startedAt && (
              <span className="faint small">{t("detail.startedAgo", { ago: formatRelative(d.startedAt, lang) })}</span>
            )}
          </div>
          <div className="sub mono">{sub.join(" · ")}</div>
        </div>
        <div className="actions">
          {d.state === "running" && (
            <>
              <button type="button" className="btn" disabled={busy} onClick={() => act("restart")}>
                {t("actions.verbs.restart")}
              </button>
              <button type="button" className="btn btn-outline-danger" disabled={busy} onClick={() => act("stop")}>
                {t("actions.verbs.stop")}
              </button>
            </>
          )}
          {d.state === "paused" && (
            <button type="button" className="btn btn-primary" disabled={busy} onClick={() => act("unpause")}>
              {t("actions.verbs.unpause")}
            </button>
          )}
          {(d.state === "exited" || d.state === "created" || d.state === "dead") && (
            <button type="button" className="btn btn-primary" disabled={busy} onClick={() => act("start")}>
              {t("actions.verbs.start")}
            </button>
          )}
          <button
            type="button"
            className="btn"
            disabled={busy || !running || terminalsFull}
            title={!running ? t("exec.notRunning") : terminalsFull ? t("errors.terminalLimit") : undefined}
            onClick={() => onExec(d)}
          >
            <Icon name="terminal" size={14} />
            {t("detail.exec")}
          </button>
          <ActionMenu
            target={d}
            disabled={busy}
            label={t("containers.actionsFor", { name: d.name })}
            onAction={act}
            onExecWith={() => onExecWith(d)}
            terminalsFull={terminalsFull}
          />
        </div>
      </header>
      {actions.failureBanner}
      {d.state !== "running" && (d.error || d.oomKilled) && (
        <div className="banner banner-danger">
          {d.oomKilled ? t("detail.oomKilled") : t("detail.lastError", { message: d.error })}
        </div>
      )}
      {gone && (
        <div className="banner banner-warn" role="status">
          <span>{t("detail.goneTitle")}</span>
          <button type="button" className="btn btn-banner" onClick={onBack}>
            {t("detail.back")}
          </button>
        </div>
      )}

      <div
        className="tabs"
        role="tablist"
        aria-label={t("detail.tabsLabel")}
        onKeyDown={(e) => onTabListKeyDown(e, TABS, tab, setTab)}
      >
        {TABS.map((x) => (
          <button
            key={x}
            type="button"
            role="tab"
            className="tab"
            aria-selected={x === tab}
            tabIndex={x === tab ? 0 : -1}
            onClick={() => setTab(x)}
          >
            {t(`detail.tabs.${x}`)}
          </button>
        ))}
      </div>

      <div className="detail-body">
        {tab === "logs" && (
          <div className="detail-cols">
            <LogsPanel serverId={serverId} containerId={d.id} containerName={d.name} running={running} />
            <aside className="detail-side" aria-label={t("detail.sideLabel")}>
              <StatCards detail={d} points={stats.points} latest={stats.latest} running={running} />
              <PortsCard detail={d} />
            </aside>
          </div>
        )}
        {tab === "stats" && <StatsTab detail={d} points={stats.points} latest={stats.latest} running={running} error={stats.error} />}
        {tab === "inspect" && <InspectTab detail={d} />}
        {tab === "env" && <EnvTab env={d.env} />}
        {tab === "mounts" && <MountsTab detail={d} onOpenVolume={onOpenVolume} onOpenNetwork={onOpenNetwork} />}
        {tab === "files" && (
          <FilesTab
            at={{ serverId, containerId: d.id, containerName: d.name }}
            running={running}
            production={production}
            place={files ?? { dir: d.workingDir || "/", file: null }}
            onPlace={setFiles}
          />
        )}
      </div>
      {actions.dialog}
    </div>
  );
}

interface StatsProps {
  detail: ContainerDetail;
  points: StatPoint[];
  latest: StatPoint | null;
  running: boolean;
}

function memLimitOf(detail: ContainerDetail, latest: StatPoint | null) {
  return detail.memoryLimit ?? (latest?.memLimit || null);
}

function StatCards({ detail, points, latest, running }: StatsProps) {
  const { t } = useTranslation();
  const f = useStatFormat();
  if (!running) {
    return (
      <div className="card">
        <p className="faint small">{t("detail.statsStopped")}</p>
      </div>
    );
  }
  const limit = memLimitOf(detail, latest);
  const memPct = latest && limit ? (latest.mem / limit) * 100 : null;
  return (
    <>
      <div className="card">
        <div className="card-head">
          <span>CPU</span>
          <span>
            {detail.cpuLimit
              ? t("detail.cpuLimit", { count: detail.cpuLimit })
              : t("detail.noLimit")}
          </span>
        </div>
        <div className="card-value">{latest?.cpu != null ? f.pct(latest.cpu) : "…"}</div>
        <LineChart points={points} value={(p) => p.cpu} format={f.pct} label={t("detail.cpuChart")} />
      </div>
      <div className="card">
        <div className="card-head">
          <span>{t("detail.memory")}</span>
          <span>{latest ? (limit ? `${f.bytes(latest.mem)} / ${f.bytes(limit)}` : f.bytes(latest.mem)) : "…"}</span>
        </div>
        <div className="card-value">{memPct != null ? f.pct(memPct) : latest ? f.bytes(latest.mem) : "…"}</div>
        {memPct != null && (
          <div className="meter" role="img" aria-label={t("detail.memUsed", { pct: f.pct(memPct) })}>
            <div className="meter-fill" style={{ width: `${Math.min(100, memPct)}%` }} />
          </div>
        )}
      </div>
      <div className="card card-grid">
        <Rate label={t("detail.netIn")} v={latest?.rx} />
        <Rate label={t("detail.netOut")} v={latest?.tx} />
        <Rate label={t("detail.diskRead")} v={latest?.read} />
        <Rate label={t("detail.diskWrite")} v={latest?.write} />
      </div>
    </>
  );
}

function Rate({ label, v }: { label: string; v: number | null | undefined }) {
  const f = useStatFormat();
  return (
    <div>
      <div className="faint">{label}</div>
      <div className="rate">{v != null ? f.rate(v) : "…"}</div>
    </div>
  );
}

function PortsCard({ detail }: { detail: ContainerDetail }) {
  const { t } = useTranslation();
  return (
    <div className="card card-list">
      <div className="faint small">{t("detail.ports")}</div>
      {detail.ports.length === 0 && <div className="faint small">{t("detail.none")}</div>}
      {detail.ports.map((p) => (
        <div key={`${p.privatePort}-${p.publicPort}-${p.protocol}`} className="mono small">
          {p.publicPort != null
            ? `${p.ip ?? "0.0.0.0"}:${p.publicPort} → ${p.privatePort}/${p.protocol}`
            : `${p.privatePort}/${p.protocol}`}
        </div>
      ))}
      <div className="faint small">{t("detail.networks")}</div>
      {detail.networks.map((n) => (
        <div key={n.name} className="mono small">
          {n.name}
          {n.ip ? ` · ${n.ip}` : ""}
        </div>
      ))}
    </div>
  );
}

function StatsTab({ detail, points, latest, running, error }: StatsProps & { error: CommandError | null }) {
  const { t } = useTranslation();
  const f = useStatFormat();
  if (!running) return <div className="empty">{t("detail.statsStopped")}</div>;
  const limit = memLimitOf(detail, latest);
  return (
    <div className="stats-grid">
      {error && (
        <div className="banner banner-danger" role="alert">
          {t("detail.statsError", { message: error.message })}
        </div>
      )}
      <Big title="CPU" value={latest?.cpu != null ? f.pct(latest.cpu) : "…"}>
        <LineChart points={points} value={(p) => p.cpu} format={f.pct} label={t("detail.cpuChart")} height={120} />
      </Big>
      <Big
        title={t("detail.memory")}
        value={latest ? f.bytes(latest.mem) : "…"}
        note={limit ? t("detail.ofLimit", { limit: f.bytes(limit) }) : t("detail.noLimit")}
      >
        <LineChart
          points={points}
          value={(p) => p.mem}
          format={f.bytes}
          label={t("detail.memChart")}
          max={limit ?? undefined}
          height={120}
        />
      </Big>
      <Big title={t("detail.netIn")} value={latest?.rx != null ? f.rate(latest.rx) : "…"}>
        <LineChart points={points} value={(p) => p.rx} format={f.rate} label={t("detail.netIn")} height={80} />
      </Big>
      <Big title={t("detail.netOut")} value={latest?.tx != null ? f.rate(latest.tx) : "…"}>
        <LineChart points={points} value={(p) => p.tx} format={f.rate} label={t("detail.netOut")} height={80} />
      </Big>
      <Big title={t("detail.diskRead")} value={latest?.read != null ? f.rate(latest.read) : "…"}>
        <LineChart points={points} value={(p) => p.read} format={f.rate} label={t("detail.diskRead")} height={80} />
      </Big>
      <Big title={t("detail.diskWrite")} value={latest?.write != null ? f.rate(latest.write) : "…"}>
        <LineChart points={points} value={(p) => p.write} format={f.rate} label={t("detail.diskWrite")} height={80} />
      </Big>
      <p className="faint small stats-note">
        {t("detail.statsNote")}
        {latest?.pids != null && ` · ${t("detail.pids", { count: latest.pids })}`}
      </p>
    </div>
  );
}

function Big({ title, value, note, children }: { title: string; value: string; note?: string; children: React.ReactNode }) {
  return (
    <section className="card">
      <div className="card-head">
        <h2>{title}</h2>
        {note && <span>{note}</span>}
      </div>
      <div className="card-value">{value}</div>
      {children}
    </section>
  );
}

function InspectTab({ detail: d }: { detail: ContainerDetail }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const when = (s: number | null) => (s ? `${new Date(s * 1000).toLocaleString(lang)} (${formatRelative(s, lang)})` : "—");
  const rows: [string, string][] = [
    [t("detail.fields.id"), d.id],
    [t("detail.fields.image"), d.image],
    [t("detail.fields.imageId"), d.imageId],
    [t("detail.fields.command"), d.command || "—"],
    [t("detail.fields.workingDir"), d.workingDir ?? "—"],
    [t("detail.fields.user"), d.user ?? "root"],
    [t("detail.fields.created"), when(d.created)],
    [t("detail.fields.started"), when(d.startedAt)],
    [t("detail.fields.finished"), when(d.finishedAt)],
    [t("detail.fields.restartPolicy"), d.restartPolicy],
    [t("detail.fields.restartCount"), String(d.restartCount)],
    [t("detail.fields.memoryLimit"), d.memoryLimit ? formatBytes(d.memoryLimit, lang) : t("detail.noLimit")],
    [t("detail.fields.cpuLimit"), d.cpuLimit ? String(d.cpuLimit) : t("detail.noLimit")],
    [t("detail.fields.tty"), d.tty ? t("detail.yes") : t("detail.no")],
  ];
  return (
    <div className="inspect">
      <dl className="kv">
        {rows.map(([k, v]) => (
          <div key={k}>
            <dt>{k}</dt>
            <dd className="mono">{v}</dd>
          </div>
        ))}
      </dl>
      <details className="raw">
        <summary>{t("detail.rawJson")}</summary>
        <pre className="mono">{d.raw}</pre>
      </details>
    </div>
  );
}

const SECRET_KEY = /(PASS|SECRET|TOKEN|KEY|CREDENTIAL|PRIVATE|AUTH)/i;
const URL_WITH_PASSWORD = /:\/\/[^/\s:@]+:[^@\s]+@/;

export function EnvTab({ env }: { env: string[] }) {
  const { t } = useTranslation();
  const [reveal, setReveal] = useState(false);
  const rows = env.map((e) => {
    const i = e.indexOf("=");
    const key = i < 0 ? e : e.slice(0, i);
    const value = i < 0 ? "" : e.slice(i + 1);
    return { key, value, secret: SECRET_KEY.test(key) || URL_WITH_PASSWORD.test(value) };
  });
  const hidden = rows.filter((r) => r.secret).length;
  return (
    <div className="env">
      <div className="env-bar">
        <span className="faint small">{t("detail.envCount", { count: rows.length })}</span>
        {hidden > 0 && (
          <label className="check">
            <input type="checkbox" checked={reveal} onChange={(e) => setReveal(e.target.checked)} />
            {t("detail.revealSecrets", { count: hidden })}
          </label>
        )}
      </div>
      {rows.length === 0 ? (
        <p className="empty">{t("detail.none")}</p>
      ) : (
        <div className="table-wrap">
          <table className="t">
            <thead>
              <tr>
                <th scope="col" style={{ width: "30%" }}>{t("detail.envKey")}</th>
                <th scope="col">{t("detail.envValue")}</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r, i) => (
                <tr key={`${r.key}-${i}`}>
                  <th scope="row" className="mono">{r.key}</th>
                  <td className="mono wrap-any">
                    {r.secret && !reveal ? (
                      <span className="faint" aria-label={t("detail.hiddenValue")}>••••••••</span>
                    ) : (
                      r.value
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

function MountsTab({
  detail: d,
  onOpenVolume,
  onOpenNetwork,
}: {
  detail: ContainerDetail;
  onOpenVolume?: (name: string) => void;
  onOpenNetwork?: (name: string) => void;
}) {
  const { t } = useTranslation();
  const labels = Object.entries(d.labels);
  return (
    <div className="mounts">
      <section className="ov-section">
        <h2>{t("detail.mounts")}</h2>
        {d.mounts.length === 0 ? (
          <p className="faint small">{t("detail.none")}</p>
        ) : (
          <div className="table-wrap">
            <table className="t">
              <thead>
                <tr>
                  <th scope="col" style={{ width: "10%" }}>{t("detail.mountType")}</th>
                  <th scope="col">{t("detail.mountSource")}</th>
                  <th scope="col" style={{ width: "28%" }}>{t("detail.mountDest")}</th>
                  <th scope="col" style={{ width: "10%" }}>{t("detail.mountMode")}</th>
                </tr>
              </thead>
              <tbody>
                {d.mounts.map((m) => (
                  <tr key={m.destination}>
                    <td>{m.kind}</td>
                    <td className="mono wrap-any">
                      {m.kind === "volume" && m.name && onOpenVolume ? (
                        <button type="button" className="row-link" onClick={() => onOpenVolume(m.name!)}>
                          {m.name}
                        </button>
                      ) : (
                        (m.name ?? m.source)
                      )}
                    </td>
                    <th scope="row" className="mono">{m.destination}</th>
                    <td>{m.readOnly ? t("detail.readOnly") : t("detail.readWrite")}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

      <section className="ov-section">
        <h2>{t("detail.networks")}</h2>
        <div className="table-wrap">
          <table className="t">
            <thead>
              <tr>
                <th scope="col">{t("detail.netName")}</th>
                <th scope="col">IP</th>
                <th scope="col">Gateway</th>
                <th scope="col">{t("detail.aliases")}</th>
              </tr>
            </thead>
            <tbody>
              {d.networks.map((n) => (
                <tr key={n.name}>
                  <th scope="row" className="mono">
                    {onOpenNetwork ? (
                      <button type="button" className="row-link" onClick={() => onOpenNetwork(n.name)}>
                        {n.name}
                      </button>
                    ) : (
                      n.name
                    )}
                  </th>
                  <td className="mono">{n.ip ?? "—"}</td>
                  <td className="mono">{n.gateway ?? "—"}</td>
                  <td className="mono">{n.aliases.length ? n.aliases.join(", ") : "—"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <p className="small">
          <span className="faint">{t("detail.ports")}: </span>
          <span className="mono">{d.ports.length ? d.ports.map(formatPort).join(", ") : t("detail.none")}</span>
        </p>
      </section>

      {labels.length > 0 && (
        <section className="ov-section">
          <h2>{t("detail.labels")}</h2>
          <dl className="kv">
            {labels.map(([k, v]) => (
              <div key={k}>
                <dt className="mono">{k}</dt>
                <dd className="mono">{v}</dd>
              </div>
            ))}
          </dl>
        </section>
      )}
    </div>
  );
}

import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type {
  CommandError,
  ContainerGroup,
  DiskPart,
  DiskUsage,
  DockerEvent,
  HostStats,
  ImageSummary,
  ServerOverview,
} from "../api/types";
import { formatBytes } from "../lib/format";
import { isError } from "./ContainersView";
import type { Tab } from "./ResourceTabs";

interface Props {
  overview: ServerOverview;
  /** Shared with the Containers tab (same query). */
  groups: ContainerGroup[] | undefined;
  onOpen: (tab: Tab) => void;
  /** Opens one Compose project's page. */
  onOpenStack: (project: string) => void;
}

export function OverviewView({ overview, groups, onOpen, onOpenStack }: Props) {
  const id = overview.profile.id;

  // Host load changes fast; the rest is slower, and /system/df is expensive
  // (the daemon measures every volume), so it is only fetched on demand.
  const host = useQuery({
    queryKey: ["hostStats", id],
    queryFn: () => api.hostStats(id),
    refetchInterval: 5_000,
  });
  const images = useQuery({
    queryKey: ["images", id],
    queryFn: () => api.listImages(id),
    refetchInterval: 60_000,
  });
  const events = useQuery({
    queryKey: ["events", id],
    queryFn: () => api.recentEvents(id),
    refetchInterval: 30_000,
  });
  const disk = useQuery({
    queryKey: ["diskUsage", id],
    queryFn: () => api.diskUsage(id),
    staleTime: 5 * 60_000,
  });

  return (
    <div className="overview">
      <div className="ov-stats">
        <ContainersCard groups={groups} onOpen={() => onOpen("containers")} />
        <ImagesCard images={images.data} disk={disk.data} onOpen={() => onOpen("images")} />
        <CpuCard stats={host.data} ncpu={overview.info?.ncpu} error={host.error} />
        <MemCard stats={host.data} error={host.error} />
      </div>

      <div className="ov-cols">
        <div className="ov-main">
          <DiskSection
            disk={disk.data}
            fs={host.data?.disk ?? null}
            loading={disk.isFetching}
            error={disk.error}
            onRefresh={() => void disk.refetch()}
          />
          <ComposeSection groups={groups} onOpen={() => onOpen("compose")} onOpenStack={onOpenStack} />
        </div>
        <div className="ov-side">
          <EventsSection
            events={events.data}
            error={events.error}
            onRetry={() => void events.refetch()}
            onOpen={() => onOpen("events")}
          />
          <ConnectionSection overview={overview} />
        </div>
      </div>
    </div>
  );
}

// ---------- stat cards ----------

function ContainersCard({ groups, onOpen }: { groups?: ContainerGroup[]; onOpen: () => void }) {
  const { t } = useTranslation();
  const all = groups?.flatMap((g) => g.containers);
  const running = all?.filter((c) => c.state === "running").length ?? 0;
  const errors = all?.filter(isError).length ?? 0;
  return (
    <button type="button" className="ov-card ov-card-link" onClick={onOpen}>
      <span className="ov-label">{t("overview.containers")}</span>
      {all ? (
        <>
          <span className="ov-value">
            {running} <small>{t("overview.ofRunning", { total: all.length })}</small>
          </span>
          <span className="ov-foot">
            <span className="muted">
              {t("overview.stopped", { count: all.length - running - errors })}
            </span>
            {errors > 0 && (
              <span className="danger-text">{t("overview.errors", { count: errors })}</span>
            )}
          </span>
        </>
      ) : (
        <Placeholder />
      )}
    </button>
  );
}

function ImagesCard({
  images,
  disk,
  onOpen,
}: {
  images?: ImageSummary[];
  disk?: DiskUsage;
  onOpen: () => void;
}) {
  const { t, i18n } = useTranslation();
  const dangling = images?.filter(isDangling).length ?? 0;
  return (
    <button type="button" className="ov-card ov-card-link" onClick={onOpen}>
      <span className="ov-label">{t("overview.images")}</span>
      {images ? (
        <>
          <span className="ov-value">
            {images.length}
            {/* Summing image sizes double-counts shared layers: use df's figure. */}
            {disk && <small> · {formatBytes(disk.images.size, i18n.language)}</small>}
          </span>
          <span className="ov-foot muted">
            {dangling > 0 ? t("overview.dangling", { count: dangling }) : t("overview.noDangling")}
          </span>
        </>
      ) : (
        <Placeholder />
      )}
    </button>
  );
}

function CpuCard({ stats, ncpu, error }: { stats?: HostStats; ncpu?: number; error: unknown }) {
  const { t, i18n } = useTranslation();
  const cpu = stats?.cpuPercent;
  return (
    <div className="ov-card">
      <span className="ov-label">
        {ncpu ? t("overview.cpuCores", { count: ncpu }) : t("overview.cpu")}
      </span>
      {cpu != null ? (
        <>
          <span className="ov-value">{Math.round(cpu).toLocaleString(i18n.language)}%</span>
          <Meter value={cpu} label={t("overview.cpuAria", { value: Math.round(cpu) })} />
        </>
      ) : (
        <Unavailable stats={stats} error={error} />
      )}
    </div>
  );
}

function MemCard({ stats, error }: { stats?: HostStats; error: unknown }) {
  const { t, i18n } = useTranslation();
  const used = stats?.memUsed;
  const total = stats?.memTotal;
  if (used == null || !total) {
    return (
      <div className="ov-card">
        <span className="ov-label">{t("overview.ram")}</span>
        <Unavailable stats={stats} error={error} />
      </div>
    );
  }
  const pct = (used / total) * 100;
  const [usedText, totalText] = bytesPair(used, total, i18n.language);
  return (
    <div className="ov-card">
      <span className="ov-label">{t("overview.ram")}</span>
      <span className="ov-value">
        {usedText} <small>/ {totalText}</small>
      </span>
      <Meter value={pct} label={t("overview.ramAria", { value: Math.round(pct) })} />
    </div>
  );
}

function Meter({ value, label }: { value: number; label: string }) {
  const v = Math.max(0, Math.min(100, value));
  return (
    <div
      className="meter"
      role="meter"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(v)}
      title={label}
    >
      <div className="meter-fill" style={{ width: `${v}%` }} />
    </div>
  );
}

function Placeholder() {
  return <span className="ov-value faint">—</span>;
}

function Unavailable({ stats, error }: { stats?: HostStats; error: unknown }) {
  const { t } = useTranslation();
  if (!stats && !error) return <Placeholder />;
  return (
    <>
      <Placeholder />
      <span className="ov-foot faint" title={(error as Partial<CommandError> | null)?.message}>
        {error ? t("overview.statsError") : t("overview.statsNone")}
      </span>
    </>
  );
}

// ---------- disk usage ----------

const DISK_PARTS = ["images", "containers", "volumes", "buildCache"] as const;
type PartKey = (typeof DISK_PARTS)[number];

function DiskSection({
  disk,
  fs,
  loading,
  error,
  onRefresh,
}: {
  disk?: DiskUsage;
  fs: HostStats["disk"];
  loading: boolean;
  error: unknown;
  onRefresh: () => void;
}) {
  const { t, i18n } = useTranslation();
  const [hover, setHover] = useState<PartKey | null>(null);
  const fmt = (n: number) => formatBytes(n, i18n.language);

  const total = disk ? DISK_PARTS.reduce((n, k) => n + disk[k].size, 0) : 0;
  const reclaimable = disk ? DISK_PARTS.reduce((n, k) => n + disk[k].reclaimable, 0) : 0;
  const shown = disk ? DISK_PARTS.filter((k) => disk[k].size > 0) : [];

  // Tooltip sits over the middle of the hovered segment, clamped near edges.
  let tipLeft = 0;
  let tipAlign = "";
  if (disk && hover && total > 0) {
    let before = 0;
    for (const k of shown) {
      if (k === hover) break;
      before += disk[k].size;
    }
    tipLeft = ((before + disk[hover].size / 2) / total) * 100;
    if (tipLeft < 18) {
      tipLeft = Math.max(0, (before / total) * 100);
      tipAlign = " tip-start";
    } else if (tipLeft > 82) {
      tipLeft = Math.min(100, ((before + disk[hover].size) / total) * 100);
      tipAlign = " tip-end";
    }
  }

  return (
    <section className="ov-section">
      <div className="ov-section-head">
        <h2>{t("overview.disk")}</h2>
        {disk && (
          <span className="muted small">
            {fs
              ? t("overview.diskOnFs", {
                  total: fmt(total),
                  path: fs.path,
                  size: fmt(fs.total),
                  pct: Math.round((fs.used / fs.total) * 100),
                })
              : fmt(total)}
          </span>
        )}
        <span className="ov-head-end">
          {disk && reclaimable > 0 && (
            <span className="small muted">
              {t("overview.reclaimable", { size: fmt(reclaimable) })}
            </span>
          )}
          <button className="btn btn-sm" type="button" onClick={onRefresh} disabled={loading}>
            {loading ? t("overview.measuring") : t("overview.refresh")}
          </button>
        </span>
      </div>

      {error ? (
        <p className="ov-inline-error" role="alert" title={(error as Partial<CommandError>).message}>
          {t("overview.diskError")}
        </p>
      ) : !disk ? (
        <p className="muted small">{t("overview.measuringLong")}</p>
      ) : total === 0 ? (
        <p className="muted small">{t("overview.diskEmpty")}</p>
      ) : (
        <>
          <div className="stack-wrap">
            <div
              className="stack"
              role="img"
              aria-label={DISK_PARTS.map(
                (k) => `${t(`overview.part.${k}`)} ${fmt(disk[k].size)}`,
              ).join(", ")}
              onMouseLeave={() => setHover(null)}
            >
              {shown.map((k) => (
                <div
                  key={k}
                  className={`stack-seg seg-${k}${hover && hover !== k ? " dim" : ""}`}
                  style={{ flexGrow: disk[k].size }}
                  onMouseEnter={() => setHover(k)}
                />
              ))}
            </div>
            {hover && (
              <div className={`viz-tip${tipAlign}`} style={{ left: `${tipLeft}%` }} role="presentation">
                <strong>{t(`overview.part.${hover}`)}</strong>
                <span>
                  {fmt(disk[hover].size)} · {Math.round((disk[hover].size / total) * 100)}%
                </span>
                <span className="muted">
                  {t("overview.partDetail", {
                    count: disk[hover].count,
                    reclaimable: fmt(disk[hover].reclaimable),
                  })}
                </span>
              </div>
            )}
          </div>
          <ul className="legend">
            {DISK_PARTS.map((k) => (
              <LegendRow
                key={k}
                part={k}
                data={disk[k]}
                active={hover === k}
                onHover={(on) => setHover(on && disk[k].size > 0 ? k : null)}
              />
            ))}
          </ul>
        </>
      )}
    </section>
  );
}

function LegendRow({
  part,
  data,
  active,
  onHover,
}: {
  part: PartKey;
  data: DiskPart;
  active: boolean;
  onHover: (on: boolean) => void;
}) {
  const { t, i18n } = useTranslation();
  return (
    <li
      className={active ? "active" : undefined}
      onMouseEnter={() => onHover(true)}
      onMouseLeave={() => onHover(false)}
    >
      <span aria-hidden="true" className={`swatch seg-${part}`} />
      <span>
        {t(`overview.part.${part}`)} <span className="faint">({data.count})</span>
      </span>
      <strong>{formatBytes(data.size, i18n.language)}</strong>
    </li>
  );
}

// ---------- compose stacks ----------

function ComposeSection({
  groups,
  onOpen,
  onOpenStack,
}: {
  groups?: ContainerGroup[];
  onOpen: () => void;
  onOpenStack: (project: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const stacks = groups?.filter((g) => g.project != null) ?? [];
  return (
    <section className="ov-section">
      <div className="ov-section-head">
        <h2>{t("overview.stacks")}</h2>
        {stacks.length > 0 && (
          <button type="button" className="link ov-head-end" onClick={onOpen}>
            {t("overview.seeAll")}
          </button>
        )}
      </div>
      {!groups ? (
        <p className="muted small">{t("loading")}</p>
      ) : stacks.length === 0 ? (
        <p className="muted small">{t("overview.noStacks")}</p>
      ) : (
        <div className="stacks">
          {stacks.map((g) => {
            const total = g.containers.length;
            const bad = g.containers.find((c) => c.state !== "running");
            const tone = g.running === total ? "ok" : g.containers.some(isError) ? "danger" : "warn";
            return (
              <button
                key={g.project}
                type="button"
                className={`stack-card tone-${tone}`}
                onClick={() => onOpenStack(g.project!)}
              >
                <span className="stack-name">{g.project}</span>
                <span className={`small ${tone}-text`}>
                  {t("overview.stackRunning", { running: g.running, total })}
                  {bad && (
                    <>
                      {" · "}
                      {bad.compose?.service ?? bad.name}{" "}
                      {(bad.state === "exited" && bad.exitCode != null
                        ? t("state.exited", { code: bad.exitCode })
                        : t(`state.${bad.state}`)
                      ).toLocaleLowerCase(i18n.language)}
                    </>
                  )}
                </span>
              </button>
            );
          })}
        </div>
      )}
    </section>
  );
}

// ---------- events ----------

function eventTone(e: DockerEvent): "danger" | "warn" | null {
  if (e.action === "oom" || e.action.includes("unhealthy")) return "danger";
  if (e.action === "die" && e.exitCode != null && e.exitCode !== 0) return "danger";
  if (e.action === "restart") return "warn";
  return null;
}

function EventsSection({
  events,
  error,
  onRetry,
  onOpen,
}: {
  events?: DockerEvent[];
  error: unknown;
  onRetry: () => void;
  onOpen: () => void;
}) {
  const { t, i18n } = useTranslation();
  return (
    <section className="ov-section">
      <div className="ov-section-head">
        <h2>{t("overview.events")}</h2>
        <button type="button" className="link ov-head-end" onClick={onOpen}>
          {t("overview.seeAll")}
        </button>
      </div>
      {error ? (
        <p className="ov-inline-error" role="alert" title={(error as Partial<CommandError>).message}>
          {t("overview.eventsError")}{" "}
          <button type="button" className="link" onClick={onRetry}>
            {t("errors.retry")}
          </button>
        </p>
      ) : !events ? (
        <p className="muted small">{t("loading")}</p>
      ) : events.length === 0 ? (
        <p className="muted small">{t("overview.noEvents")}</p>
      ) : (
        <ol className="events">
          {events.map((e, i) => {
            const tone = eventTone(e);
            return (
              <li key={`${e.time}-${i}`}>
                <time
                  className="mono faint"
                  dateTime={new Date(e.time * 1000).toISOString()}
                  title={new Date(e.time * 1000).toLocaleString(i18n.language)}
                >
                  {eventTime(e.time, i18n.language, t("overview.yesterday"))}
                </time>
                <span className="event-text">
                  <strong className={tone ? `${tone}-text` : undefined}>{e.action}</strong>{" "}
                  <span className="ellipsis" title={e.name}>
                    {e.name}
                  </span>
                  {e.action === "die" && e.exitCode != null && (
                    <span className="muted"> exit {e.exitCode}</span>
                  )}
                </span>
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}

/** "10:21" today, "Hôm qua" yesterday, otherwise a short date. */
function eventTime(unix: number, locale: string, yesterday: string, now = new Date()): string {
  const d = new Date(unix * 1000);
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diffDays = Math.round((day(now) - day(d)) / 86_400_000);
  if (diffDays === 0) return d.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" });
  if (diffDays === 1) return yesterday;
  return d.toLocaleDateString(locale, { day: "2-digit", month: "2-digit" });
}

// ---------- connection ----------

function ConnectionSection({ overview }: { overview: ServerOverview }) {
  const { t } = useTranslation();
  const { connection, info, profile, hostKeyVerified } = overview;
  const auth = profile.auth;
  return (
    <section className="ov-section">
      <h2>{t("overview.connection")}</h2>
      <dl className="ov-dl">
        <dt>{t("overview.method")}</dt>
        <dd>{connection.state === "connected" ? t(`transport.${connection.transport}`) : "—"}</dd>
        <dt>{t("overview.latency")}</dt>
        <dd className="mono">
          {connection.state === "connected" ? `${connection.latencyMs} ms` : "—"}
        </dd>
        <dt>Docker API</dt>
        <dd className="mono">{info ? `v${info.apiVersion}` : "—"}</dd>
        <dt>Compose</dt>
        <dd className="mono">{info?.composeVersion ? `v${info.composeVersion}` : "—"}</dd>
        <dt>{t("overview.auth")}</dt>
        <dd className="ellipsis" title={auth.kind === "keyFile" ? auth.path : undefined}>
          {t(`serverForm.authKind.${auth.kind}`)}
          {auth.kind === "keyFile" && <span className="muted"> · {fileName(auth.path)}</span>}
        </dd>
        <dt>Host key</dt>
        <dd
          className={
            hostKeyVerified === true ? "ok-text" : hostKeyVerified === false ? "warn-text" : "muted"
          }
        >
          {hostKeyVerified === true
            ? t("overview.keyVerified")
            : hostKeyVerified === false
              ? t("overview.keyTofu")
              : t("overview.keySample")}
        </dd>
      </dl>
    </section>
  );
}

// ---------- helpers ----------

function isDangling(i: ImageSummary) {
  return i.tags.length === 0 || i.tags.every((tag) => tag === "<none>:<none>");
}

function fileName(path: string) {
  return path.split(/[\\/]/).pop() || path;
}

/** "9.8" / "16 GB": both in the unit of the total, like the design. */
function bytesPair(used: number, total: number, locale: string): [string, string] {
  const totalText = formatBytes(total, locale);
  const unit = totalText.split(" ").pop()!;
  const pow = ["B", "KB", "MB", "GB", "TB"].indexOf(unit);
  const v = used / 1024 ** Math.max(pow, 0);
  return [v.toLocaleString(locale, { maximumFractionDigits: v >= 100 ? 0 : 1 }), totalText];
}

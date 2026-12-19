import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, ContainerStats, ServerId } from "../api/types";
import { formatBytes, formatPercent } from "../lib/format";

/** One poll, turned into figures the UI can show. Rates need the poll before. */
export interface StatPoint {
  t: number;
  cpu: number | null;
  mem: number;
  memLimit: number;
  rx: number | null;
  tx: number | null;
  read: number | null;
  write: number | null;
  pids: number | null;
}

const POLL_MS = 3000;
/** Charts show the last five minutes. */
export const WINDOW_MS = 5 * 60 * 1000;

function toPoint(s: ContainerStats, prev: ContainerStats | null): StatPoint {
  const dt = prev ? (s.readMs - prev.readMs) / 1000 : 0;
  const rate = (a: number, b: number) => (prev && dt > 0 && a >= b ? (a - b) / dt : null);
  let cpu = s.cpuPercent;
  // A one-shot sample has no previous CPU reading: use our own last poll.
  if (cpu == null && prev && s.systemCpu > prev.systemCpu) {
    cpu = ((s.cpuTotal - prev.cpuTotal) / (s.systemCpu - prev.systemCpu)) * s.onlineCpus * 100;
  }
  return {
    t: s.readMs,
    cpu: cpu != null && cpu >= 0 ? cpu : null,
    mem: s.memUsed,
    memLimit: s.memLimit,
    rx: rate(s.netRx, prev?.netRx ?? 0),
    tx: rate(s.netTx, prev?.netTx ?? 0),
    read: rate(s.blkRead, prev?.blkRead ?? 0),
    write: rate(s.blkWrite, prev?.blkWrite ?? 0),
    pids: s.pids,
  };
}

/** Polls stats while `enabled` and keeps five minutes of history. */
export function useStatsHistory(serverId: ServerId, containerId: string, enabled: boolean) {
  const [points, setPoints] = useState<StatPoint[]>([]);
  const [error, setError] = useState<CommandError | null>(null);
  const prev = useRef<ContainerStats | null>(null);

  useEffect(() => {
    setPoints([]);
    prev.current = null;
  }, [serverId, containerId]);

  useEffect(() => {
    if (!enabled) return;
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout>;
    const tick = async () => {
      try {
        const s = await api.containerStats(serverId, containerId);
        if (cancelled) return;
        const p = toPoint(s, prev.current);
        prev.current = s;
        setError(null);
        setPoints((old) => [...old.filter((x) => x.t > p.t - WINDOW_MS && x.t < p.t), p]);
      } catch (e) {
        if (!cancelled) setError(e as CommandError);
      }
      if (!cancelled) timer = setTimeout(tick, POLL_MS);
    };
    void tick();
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [serverId, containerId, enabled]);

  return { points, latest: points.at(-1) ?? null, error };
}

function niceMax(v: number): number {
  if (v <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  for (const m of [1, 2, 2.5, 5, 10]) if (m * p >= v) return m * p;
  return 10 * p;
}

/**
 * One series over the last five minutes, with a hover readout. Thin 2px
 * line, recessive baseline, no legend (single series).
 */
export function LineChart({
  points,
  value,
  format,
  label,
  max,
  height = 44,
}: {
  points: StatPoint[];
  value: (p: StatPoint) => number | null;
  format: (v: number) => string;
  label: string;
  /** Fixed top of the scale (e.g. the memory limit); otherwise from the data. */
  max?: number;
  height?: number;
}) {
  const { i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const [hover, setHover] = useState<number | null>(null);
  const series = points.filter((p) => value(p) != null);
  const end = points.at(-1)?.t ?? 0;
  const start = end - WINDOW_MS;
  const values = series.map((p) => value(p)!);
  const top = max && max > 0 ? max : niceMax(Math.max(...values, 0) * 1.15);

  const x = (t: number) => ((t - start) / WINDOW_MS) * 100;
  const y = (v: number) => 100 - Math.min(1, v / top) * 100;
  const d = series.map((p, i) => `${i ? "L" : "M"}${x(p.t).toFixed(2)},${y(value(p)!).toFixed(2)}`).join("");

  const lo = values.length ? Math.min(...values) : 0;
  const hi = values.length ? Math.max(...values) : 0;
  const summary = values.length ? `${label}: ${format(lo)} – ${format(hi)}` : label;
  const h = hover != null ? series[hover] : null;

  return (
    <div
      className="chart"
      style={{ height }}
      role="img"
      aria-label={summary}
      onMouseMove={(e) => {
        if (series.length === 0) return;
        const r = e.currentTarget.getBoundingClientRect();
        const t = start + ((e.clientX - r.left) / r.width) * WINDOW_MS;
        let best = 0;
        for (let i = 1; i < series.length; i++)
          if (Math.abs(series[i].t - t) < Math.abs(series[best].t - t)) best = i;
        setHover(best);
      }}
      onMouseLeave={() => setHover(null)}
    >
      <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
        <line x1="0" y1="100" x2="100" y2="100" className="chart-base" vectorEffect="non-scaling-stroke" />
        {d && <path d={d} className="chart-line" vectorEffect="non-scaling-stroke" />}
      </svg>
      {h && (
        <>
          <span className="chart-cross" style={{ left: `${x(h.t)}%` }} />
          <span className="chart-dot" style={{ left: `${x(h.t)}%`, top: `${y(value(h)!)}%` }} />
          <span className={`viz-tip chart-tip${x(h.t) > 60 ? " left" : ""}`} style={{ left: `${x(h.t)}%` }}>
            <strong>{format(value(h)!)}</strong>
            <span className="faint">{new Date(h.t).toLocaleTimeString(lang, { hour12: false })}</span>
          </span>
        </>
      )}
      {series.length > 0 && <span className="chart-max faint">{format(top)}</span>}
    </div>
  );
}

export function useStatFormat() {
  const { i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  return {
    pct: (v: number) => formatPercent(v, lang),
    bytes: (v: number) => formatBytes(v, lang),
    rate: (v: number) => `${formatBytes(v, lang)}/s`,
  };
}

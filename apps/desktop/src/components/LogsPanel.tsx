import { Fragment, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, LogLine, ServerId } from "../api/types";
import { Select } from "./Select";

const TAILS = [200, 500, 1000, 5000] as const;
const SINCE = { all: null, "15m": 15 * 60, "1h": 3600, "24h": 86_400 } as const;
type Since = keyof typeof SINCE;
const FOLLOW_MS = 2000;
/** Lines kept in memory while following; older ones drop off the top. */
const KEEP = 10_000;

function lastTs(lines: LogLine[]): string | null {
  for (let i = lines.length - 1; i >= 0; i--) if (lines[i].ts) return lines[i].ts;
  return null;
}

type Level = "error" | "warn" | null;
const ERROR_RE = /\b(ERROR|ERR|FATAL|PANIC|CRIT(ICAL)?|EMERG)\b|level=(error|fatal|panic)/;
const WARN_RE = /\b(WARN|WARNING)\b|level=warn/;

function levelOf(text: string): Level {
  if (ERROR_RE.test(text)) return "error";
  if (WARN_RE.test(text)) return "warn";
  return null;
}

/** `2024-12-19T10:21:03.112000000Z` → local `10:21:03.112`. */
function shortTime(ts: string, lang: string): string {
  const d = new Date(`${ts.slice(0, 23)}Z`);
  if (Number.isNaN(d.getTime())) return ts;
  return `${d.toLocaleTimeString(lang, { hour12: false })}.${String(d.getMilliseconds()).padStart(3, "0")}`;
}

function highlight(text: string, q: string) {
  if (!q) return text;
  const lower = text.toLowerCase();
  const parts: React.ReactNode[] = [];
  let at = 0;
  for (let i = lower.indexOf(q); i >= 0; i = lower.indexOf(q, i + q.length)) {
    parts.push(text.slice(at, i), <mark key={i}>{text.slice(i, i + q.length)}</mark>);
    at = i + q.length;
  }
  parts.push(text.slice(at));
  return parts.map((p, i) => <Fragment key={i}>{p}</Fragment>);
}

interface Props {
  serverId: ServerId;
  containerId: string;
  containerName: string;
  running: boolean;
}

export function LogsPanel({ serverId, containerId, containerName, running }: Props) {
  const { t, i18n } = useTranslation();
  const uid = useId();
  const lang = i18n.resolvedLanguage ?? "vi";
  const [lines, setLines] = useState<LogLine[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState<CommandError | null>(null);
  const [follow, setFollow] = useState(running);
  const [tail, setTail] = useState<number>(500);
  const [since, setSince] = useState<Since>("all");
  const [query, setQuery] = useState("");
  const [onlyMatches, setOnlyMatches] = useState(false);
  const [showTime, setShowTime] = useState(true);
  const [wrap, setWrap] = useState(false);
  const [stuck, setStuck] = useState(true);
  const after = useRef<string | null>(null);
  /** Unix seconds of the first fetch: following starts there when it found nothing. */
  const fetchedAt = useRef(0);
  const box = useRef<HTMLDivElement>(null);

  // First page: the last `tail` lines.
  useEffect(() => {
    let cancelled = false;
    setLoaded(false);
    setError(null);
    setLines([]);
    after.current = null;
    fetchedAt.current = Math.floor(Date.now() / 1000);
    const s = SINCE[since];
    api
      .containerLogs(serverId, containerId, {
        tail,
        since: s == null ? null : fetchedAt.current - s,
        after: null,
      })
      .then((ls) => {
        if (cancelled) return;
        setLines(ls);
        after.current = lastTs(ls);
        setLoaded(true);
        setStuck(true);
      })
      .catch((e) => !cancelled && setError(e as CommandError));
    return () => {
      cancelled = true;
    };
  }, [serverId, containerId, tail, since]);

  // Following: ask for what came after the last line, every two seconds.
  useEffect(() => {
    if (!follow || !loaded) return;
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout>;
    const tick = async () => {
      try {
        const ls = await api.containerLogs(serverId, containerId, {
          tail: null,
          after: after.current,
          since: after.current ? null : fetchedAt.current,
        });
        if (cancelled) return;
        if (ls.length > 0) {
          after.current = lastTs(ls) ?? after.current;
          setLines((old) => {
            const all = old.concat(ls);
            return all.length > KEEP ? all.slice(all.length - KEEP) : all;
          });
        }
        setError(null);
      } catch (e) {
        if (!cancelled) setError(e as CommandError);
      }
      if (!cancelled) timer = setTimeout(tick, FOLLOW_MS);
    };
    timer = setTimeout(tick, FOLLOW_MS);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [follow, loaded, serverId, containerId]);

  useEffect(() => setFollow(running), [running]);

  const q = query.trim().toLowerCase();
  const matchCount = useMemo(
    () => (q ? lines.reduce((n, l) => n + (l.text.toLowerCase().includes(q) ? 1 : 0), 0) : 0),
    [lines, q],
  );
  const shown = q && onlyMatches ? lines.filter((l) => l.text.toLowerCase().includes(q)) : lines;

  // Stay at the bottom while new lines arrive, unless the user scrolled up.
  useLayoutEffect(() => {
    const el = box.current;
    if (el && stuck) el.scrollTop = el.scrollHeight;
  }, [shown, stuck]);

  const download = () => {
    const text = lines.map((l) => (l.ts ? `${l.ts} ${l.text}` : l.text)).join("\n");
    const url = URL.createObjectURL(new Blob([text + "\n"], { type: "text/plain" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = `${containerName}.log`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  return (
    <section className="logs" aria-label={t("logs.label")}>
      <div className="logs-bar">
        <button
          type="button"
          className={follow ? "btn btn-sm btn-accent" : "btn btn-sm"}
          aria-pressed={follow}
          onClick={() => setFollow((f) => !f)}
        >
          <span aria-hidden="true" className={follow ? "dot dot-accent" : "dot dot-off"} />
          {t("logs.follow")}
        </button>
        <div className="inline-field">
          <label htmlFor={`${uid}-tail`}>{t("logs.tail")}</label>
          <Select
            id={`${uid}-tail`}
            variant="sm"
            value={String(tail)}
            options={TAILS.map((n) => ({ value: String(n), label: t("logs.lines", { count: n }) }))}
            onChange={(v) => setTail(Number(v))}
          />
        </div>
        <div className="inline-field">
          <label htmlFor={`${uid}-since`}>{t("logs.since")}</label>
          <Select
            id={`${uid}-since`}
            variant="sm"
            value={since}
            options={(Object.keys(SINCE) as Since[]).map((k) => ({
              value: k,
              label: t(`logs.sinceOptions.${k}`),
            }))}
            onChange={(v) => setSince(v)}
          />
        </div>
        <label className="search logs-search">
          <span className="sr-only">{t("logs.search")}</span>
          <svg aria-hidden="true" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
            <circle cx="11" cy="11" r="7" />
            <path d="m20 20-3.5-3.5" />
          </svg>
          <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("logs.searchPlaceholder")} />
          {q && <span className="faint">{t("logs.matches", { count: matchCount })}</span>}
        </label>
        <label className="check">
          <input type="checkbox" checked={onlyMatches} onChange={(e) => setOnlyMatches(e.target.checked)} disabled={!q} />
          {t("logs.onlyMatches")}
        </label>
        <label className="check">
          <input type="checkbox" checked={showTime} onChange={(e) => setShowTime(e.target.checked)} />
          {t("logs.time")}
        </label>
        <label className="check">
          <input type="checkbox" checked={wrap} onChange={(e) => setWrap(e.target.checked)} />
          {t("logs.wrap")}
        </label>
        <button type="button" className="btn btn-sm" onClick={download} disabled={lines.length === 0}>
          {t("logs.download")}
        </button>
      </div>

      <div
        ref={box}
        className={`log-lines mono${wrap ? " wrap" : ""}`}
        tabIndex={0}
        onScroll={(e) => {
          const el = e.currentTarget;
          setStuck(el.scrollHeight - el.scrollTop - el.clientHeight < 24);
        }}
      >
        {!loaded && !error && <p className="log-note">{t("loading")}</p>}
        {loaded && lines.length === 0 && <p className="log-note">{t("logs.empty")}</p>}
        {shown.map((l, i) => {
          const level = levelOf(l.text);
          return (
            <div
              key={`${l.ts ?? ""}-${i}`}
              className={`log-line${level ? ` lv-${level}` : ""}${l.stream === "stderr" ? " stderr" : ""}`}
            >
              {showTime && l.ts && (
                <time className="ts" dateTime={l.ts} title={l.ts}>
                  {shortTime(l.ts, lang)}
                </time>
              )}
              <span className="msg">{highlight(l.text, q)}</span>
            </div>
          );
        })}
      </div>

      <div className="logs-foot">
        {error ? (
          <span className="danger-text" role="alert" title={error.message}>
            {t("logs.error", { message: error.message })}
          </span>
        ) : follow ? (
          <span className="ok-text">● {t("logs.streaming")}</span>
        ) : (
          <span>{t("logs.paused")}</span>
        )}
        <span>{t("logs.count", { count: lines.length })}</span>
        <span>stdout + stderr</span>
        <span className="spacer" />
        {!stuck ? (
          <button
            type="button"
            className="link"
            onClick={() => {
              setStuck(true);
            }}
          >
            {t("logs.jumpToEnd")}
          </button>
        ) : (
          follow && <span>{t("logs.scrollToPause")}</span>
        )}
      </div>
    </section>
  );
}

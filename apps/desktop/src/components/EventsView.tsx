import { useQueryClient } from "@tanstack/react-query";
import { Fragment, useCallback, useDeferredValue, useEffect, useId, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type {
  CommandError,
  ContainerSummary,
  DockerEvent,
  ImageSummary,
  NetworkSummary,
  ServerId,
  VolumeSummary,
} from "../api/types";
import {
  compareNano,
  eventKey,
  eventSummaryParts,
  eventTone,
  formatEventFullTime,
  formatEventTime,
  isProblemEvent,
} from "../lib/events";
import { formatRelative } from "../lib/format";
import { useEventSource } from "./EventSource";
import { Icon } from "./Icon";
import { RowMenu } from "./RowMenu";
import { Select } from "./Select";

const WINDOWS = {
  "15m": 15 * 60,
  "1h": 3600,
  "6h": 6 * 3600,
  "24h": 24 * 3600,
  "7d": 7 * 24 * 3600,
  /** Everything the recorder saved. */
  all: null,
} as const;
type WindowKey = keyof typeof WINDOWS;

const KINDS = ["all", "container", "image", "volume", "network", "daemon"] as const;
type KindFilter = (typeof KINDS)[number];

/** Incremental live poll interval when following is active. */
const FOLLOW_MS = 3_000;
/** Max events kept in memory while live-following. */
const MAX_KEEP = 1_000;
/** Duration (ms) a newly arrived live event keeps its subtle highlight. */
const FRESH_MS = 4_000;

interface Props {
  serverId: ServerId;
  serverName: string;
  production: boolean;
  containers: ContainerSummary[] | undefined;
  volumes: VolumeSummary[] | undefined;
  networks: NetworkSummary[] | undefined;
  onOpenContainer: (id: string) => void;
  onOpenImage: (id: string) => void;
  onOpenVolume: (name: string) => void;
  onOpenNetwork: (ref: string) => void;
}

interface IndexedEvent {
  key: string;
  event: DockerEvent;
  search: string;
  summary: string[];
}

function indexEvent(e: DockerEvent): IndexedEvent {
  const attrText = Object.entries(e.attributes)
    .map(([k, v]) => `${k}=${v}`)
    .join(" ");
  return {
    key: eventKey(e),
    event: e,
    search: `${e.kind} ${e.action} ${e.name} ${e.actorId} ${attrText}`.toLowerCase(),
    summary: eventSummaryParts(e),
  };
}

function newestNano(events: DockerEvent[]): string | null {
  let max: string | null = null;
  for (const e of events) {
    if (e.timeNano != null && (max == null || compareNano(e.timeNano, max) > 0)) {
      max = e.timeNano;
    }
  }
  return max;
}

export function EventsView({
  serverId,
  serverName,
  production,
  containers,
  volumes,
  networks,
  onOpenContainer,
  onOpenImage,
  onOpenVolume,
  onOpenNetwork,
}: Props) {
  const { t, i18n } = useTranslation();
  const queryClient = useQueryClient();
  const uid = useId();
  const lang = i18n.resolvedLanguage ?? "vi";

  // Each source keeps its own window: the daemon has no "all".
  const [windows, setWindows] = useState<{ ram: WindowKey; stored: WindowKey }>({
    ram: "24h",
    stored: "all",
  });
  /** Bumped to load again after the recorder changed. */
  const [reload, setReload] = useState(0);
  const { stored, source, ...recorder } = useEventSource({
    serverId,
    production,
    onChanged: () => setReload((n) => n + 1),
  });
  const windowKey = windows[source];
  const [follow, setFollow] = useState(true);
  const [includeNoisy, setIncludeNoisy] = useState(false);
  const [kind, setKind] = useState<KindFilter>("all");
  const [problemsOnly, setProblemsOnly] = useState(false);
  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);

  const [items, setItems] = useState<IndexedEvent[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [truncated, setTruncated] = useState(false);
  const [hiddenNoisy, setHiddenNoisy] = useState(0);
  const [error, setError] = useState<CommandError | null>(null);
  const [lastUpdated, setLastUpdated] = useState<Date | null>(null);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [freshKeys, setFreshKeys] = useState<Set<string>>(() => new Set());

  const cursorRef = useRef<{ serverTime: number | null; afterNano: string | null }>({
    serverTime: null,
    afterNano: null,
  });
  const fetchGenRef = useRef(0);
  const freshTimersRef = useRef<ReturnType<typeof setTimeout>[]>([]);

  useEffect(() => {
    return () => {
      for (const timer of freshTimersRef.current) clearTimeout(timer);
      freshTimersRef.current = [];
    };
  }, []);

  const loadWindow = useCallback(
    async (silent = false) => {
      const gen = ++fetchGenRef.current;
      if (!silent) setRefreshing(true);
      setError(null);
      try {
        const page = await api.listEvents(serverId, {
          windowSecs: WINDOWS[windowKey],
          includeNoisy,
          stored,
        });
        if (gen !== fetchGenRef.current) return;
        const indexed = page.events.map(indexEvent);
        setItems(indexed);
        setTruncated(page.truncated);
        setHiddenNoisy(page.hiddenNoisy ?? 0);
        setLoaded(true);
        setLastUpdated(new Date());
        cursorRef.current = {
          serverTime: page.serverTime,
          afterNano: newestNano(page.events),
        };
      } catch (e) {
        if (gen !== fetchGenRef.current) return;
        setError(e as CommandError);
        setLoaded(true);
      } finally {
        if (gen === fetchGenRef.current) setRefreshing(false);
      }
    },
    [serverId, windowKey, includeNoisy, stored],
  );

  // Initial load & reload when server, time window, or noisy toggle changes.
  useEffect(() => {
    setLoaded(false);
    setItems([]);
    setExpanded(null);
    setFreshKeys(new Set());
    void loadWindow(false);
  }, [loadWindow, reload]);

  // Live incremental polling when following is enabled.
  useEffect(() => {
    if (!follow || !loaded) return;
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout>;
    const genAtStart = fetchGenRef.current;

    const tick = async () => {
      const cursor = cursorRef.current;
      if (cursor.serverTime == null) {
        if (!cancelled) timer = setTimeout(tick, FOLLOW_MS);
        return;
      }
      try {
        const page = await api.listEvents(serverId, {
          since: cursor.serverTime,
          afterNano: cursor.afterNano,
          includeNoisy,
          stored,
        });
        if (cancelled || genAtStart !== fetchGenRef.current) return;
        const nextNano = newestNano(page.events);
        cursorRef.current = {
          serverTime: page.serverTime,
          afterNano:
            nextNano != null && (cursor.afterNano == null || compareNano(nextNano, cursor.afterNano) > 0)
              ? nextNano
              : cursor.afterNano,
        };
        if (page.hiddenNoisy > 0) {
          setHiddenNoisy((prev) => prev + page.hiddenNoisy);
        }
        setLastUpdated(new Date());
        setError(null);

        if (page.events.length > 0) {
          const incoming = page.events.map(indexEvent);
          const addedKeys: string[] = [];
          setItems((prev) => {
            const seen = new Set(prev.map((x) => x.key));
            const uniqueNew = incoming.filter((x) => {
              if (seen.has(x.key)) return false;
              seen.add(x.key);
              addedKeys.push(x.key);
              return true;
            });
            if (uniqueNew.length === 0) return prev;
            const merged = uniqueNew.concat(prev);
            return merged.length > MAX_KEEP ? merged.slice(0, MAX_KEEP) : merged;
          });
          if (addedKeys.length > 0) {
            setFreshKeys((prev) => {
              const next = new Set(prev);
              for (const k of addedKeys) next.add(k);
              return next;
            });
            const clearTimer = setTimeout(() => {
              setFreshKeys((prev) => {
                const next = new Set(prev);
                for (const k of addedKeys) next.delete(k);
                return next;
              });
            }, FRESH_MS);
            freshTimersRef.current.push(clearTimer);
          }
        }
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
  }, [follow, loaded, serverId, includeNoisy, stored]);

  // Fast resource lookups so clickable event names only link to live objects.
  const containerLookup = useMemo(() => {
    const byId = new Map<string, string>();
    const byName = new Map<string, string>();
    for (const c of containers ?? []) {
      byId.set(c.id, c.id);
      byName.set(c.name, c.id);
    }
    return { byId, byName };
  }, [containers]);

  const volumeSet = useMemo(() => new Set((volumes ?? []).map((v) => v.name)), [volumes]);

  const networkLookup = useMemo(() => {
    const byId = new Map<string, string>();
    const byName = new Map<string, string>();
    for (const n of networks ?? []) {
      byId.set(n.id, n.id);
      byName.set(n.name, n.id);
    }
    return { byId, byName };
  }, [networks]);

  const resolveLink = useCallback(
    (e: DockerEvent): (() => void) | null => {
      if (e.kind === "container") {
        const id = containerLookup.byId.get(e.actorId) ?? containerLookup.byName.get(e.name);
        return id ? () => onOpenContainer(id) : null;
      }
      if (e.kind === "volume") {
        const name = volumeSet.has(e.name) ? e.name : volumeSet.has(e.actorId) ? e.actorId : null;
        return name ? () => onOpenVolume(name) : null;
      }
      if (e.kind === "network") {
        const id = networkLookup.byId.get(e.actorId) ?? networkLookup.byName.get(e.name);
        return id ? () => onOpenNetwork(id) : null;
      }
      if (e.kind === "image" && e.action !== "delete" && e.action !== "untag") {
        const cached = queryClient.getQueryData<ImageSummary[]>(["images", serverId]);
        if (cached) {
          const hit = cached.find(
            (img) => img.id === e.actorId || img.tags.includes(e.name) || img.tags.includes(e.actorId),
          );
          return hit ? () => onOpenImage(hit.id) : null;
        }
        const ref = e.actorId || e.name;
        return ref ? () => onOpenImage(ref) : null;
      }
      return null;
    },
    [
      containerLookup,
      volumeSet,
      networkLookup,
      queryClient,
      serverId,
      onOpenContainer,
      onOpenVolume,
      onOpenNetwork,
      onOpenImage,
    ],
  );

  // Kind chip counts reflect the current problemsOnly toggle so numbers stay consistent.
  const baseItems = useMemo(
    () => (problemsOnly ? items.filter((x) => isProblemEvent(x.event)) : items),
    [items, problemsOnly],
  );

  const kindCounts = useMemo(() => {
    const counts: Record<KindFilter, number> = {
      all: baseItems.length,
      container: 0,
      image: 0,
      volume: 0,
      network: 0,
      daemon: 0,
    };
    for (const x of baseItems) {
      const k = x.event.kind as KindFilter;
      if (k in counts) counts[k] += 1;
    }
    return counts;
  }, [baseItems]);

  const problemCount = useMemo(
    () => items.reduce((n, x) => n + (isProblemEvent(x.event) ? 1 : 0), 0),
    [items],
  );

  const q = deferredQuery.trim().toLowerCase();
  const visible = useMemo(() => {
    return baseItems.filter((x) => {
      if (kind !== "all" && x.event.kind !== kind) return false;
      if (q && !x.search.includes(q)) return false;
      return true;
    });
  }, [baseItems, kind, q]);

  const copyText = (key: string, text: string) => {
    void navigator.clipboard?.writeText(text);
    setCopiedKey(key);
    setTimeout(() => setCopiedKey((cur) => (cur === key ? null : cur)), 1500);
  };

  const exportJson = () => {
    const payload = JSON.stringify(
      visible.map((x) => x.event),
      null,
      2,
    );
    const url = URL.createObjectURL(new Blob([payload + "\n"], { type: "application/json" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = `${serverName}-events.json`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  const hasFilters = kind !== "all" || problemsOnly || q.length > 0;
  const resetFilters = () => {
    setKind("all");
    setProblemsOnly(false);
    setQuery("");
  };

  const nowDate = new Date();

  return (
    <div className="events-page">
      <div className="toolbar events-toolbar">
        <button
          type="button"
          className={follow ? "btn btn-accent" : "btn"}
          aria-pressed={follow}
          onClick={() => setFollow((f) => !f)}
        >
          <span aria-hidden="true" className={follow ? "dot dot-ok dot-pulse" : "dot dot-off"} />
          {follow ? t("events.live") : t("events.pausedBtn")}
        </button>

        <div className="inline-field">
          <label htmlFor={`${uid}-source`}>{t("eventSource.label")}</label>
          <Select
            id={`${uid}-source`}
            variant="sm"
            value={source}
            disabled={recorder.checking}
            options={[
              { value: "ram", label: t("eventSource.ram") },
              { value: "stored", label: t("eventSource.stored") },
            ]}
            onChange={recorder.select}
          />
        </div>

        <div className="inline-field">
          <label htmlFor={`${uid}-window`}>{t("events.window")}</label>
          <Select
            id={`${uid}-window`}
            variant="sm"
            value={windowKey}
            options={(Object.keys(WINDOWS) as WindowKey[]).filter((k) => stored || k !== "all").map((k) => ({
              value: k,
              label: t(`events.windows.${k}`),
            }))}
            onChange={(v) => setWindows((w) => ({ ...w, [source]: v }))}
          />
        </div>

        <label className="search events-search">
          <Icon name="search" />
          <span className="sr-only">{t("events.filterLabel")}</span>
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("events.filterPlaceholder")}
          />
        </label>

        <div className="toolbar-actions">
          <button
            type="button"
            className="btn"
            onClick={() => void loadWindow(false)}
            disabled={refreshing}
          >
            <Icon name="refresh" />
            {t("events.refresh")}
          </button>
          <button
            type="button"
            className="btn"
            onClick={exportJson}
            disabled={visible.length === 0}
          >
            <Icon name="download" />
            {t("events.export")}
          </button>
          {stored && (
            <RowMenu
              label={t("eventSource.menu")}
              items={[{ label: t("eventSource.removeItem"), danger: true, onClick: recorder.askRemove }]}
            />
          )}
        </div>
      </div>

      {recorder.banner && <div className="banners">{recorder.banner}</div>}
      {recorder.dialogs}

      <div className="events-subbar">
        <div className="chips" role="group" aria-label={t("events.kindLabel")}>
          {KINDS.map((k) => (
            <button
              key={k}
              type="button"
              className="chip"
              aria-pressed={kind === k}
              onClick={() => setKind(k)}
            >
              {t(`events.kinds.${k}`)} {loaded ? kindCounts[k] : ""}
            </button>
          ))}
        </div>
        <div className="events-toggles">
          <label className="check">
            <input
              type="checkbox"
              checked={problemsOnly}
              onChange={(e) => setProblemsOnly(e.target.checked)}
            />
            {t("events.problemsOnly")}
            {loaded && problemCount > 0 && <span className="ev-pill-count">{problemCount}</span>}
          </label>
          {!stored && (
            <label className="check" title={t("events.includeNoisyHint")}>
              <input
                type="checkbox"
                checked={includeNoisy}
                onChange={(e) => setIncludeNoisy(e.target.checked)}
              />
              {t("events.includeNoisy")}
              {loaded && !includeNoisy && hiddenNoisy > 0 && (
                <span className="ev-pill-count ev-pill-muted">{hiddenNoisy}</span>
              )}
            </label>
          )}
        </div>
      </div>

      <div className="groups events-body">
        {!loaded && !error ? (
          <p className="empty">{t("loading")}</p>
        ) : error?.code === "noEventStore" ? (
          <div className="empty" role="status">
            <p>{t("errors.noEventStore")}</p>
            <p>
              <button type="button" className="btn btn-primary" onClick={recorder.askInstall}>
                {t("eventSource.install")}
              </button>
            </p>
          </div>
        ) : error && items.length === 0 ? (
          <div className="empty" role="alert">
            <p title={error.message}>{t("events.loadError")}</p>
            {error.message && <p className="mono faint">{error.message}</p>}
            <p>
              <button type="button" className="btn" onClick={() => void loadWindow(false)}>
                {t("errors.retry")}
              </button>
            </p>
          </div>
        ) : (
          <section className="group events-card">
            {visible.length === 0 ? (
              <div className="events-empty">
                {hasFilters ? (
                  <>
                    <p>{t("events.emptyFiltered")}</p>
                    <button type="button" className="btn btn-sm" onClick={resetFilters}>
                      {t("events.clearFilters")}
                    </button>
                  </>
                ) : stored ? (
                  <p>{t("eventSource.empty")}</p>
                ) : !includeNoisy && hiddenNoisy > 0 ? (
                  <>
                    <p>{t("events.emptyOnlyNoisy", { count: hiddenNoisy })}</p>
                    <p className="small faint">{t("events.emptyOnlyNoisyHint")}</p>
                    <button type="button" className="btn btn-sm" onClick={() => setIncludeNoisy(true)}>
                      {t("events.showNoisy", { count: hiddenNoisy })}
                    </button>
                  </>
                ) : (
                  <p>{t("events.emptyWindow")}</p>
                )}
              </div>
            ) : (
              <table className="t events-tbl">
                <thead>
                  <tr>
                    <th className="ev-col-time">{t("events.cols.time")}</th>
                    <th className="ev-col-kind">{t("events.cols.kind")}</th>
                    <th className="ev-col-action">{t("events.cols.action")}</th>
                    <th className="ev-col-name">{t("events.cols.resource")}</th>
                    <th className="ev-col-details">{t("events.cols.details")}</th>
                    <th className="ev-col-expand">
                      <span className="sr-only">{t("events.cols.inspect")}</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {visible.map((row) => {
                    const { event: e, key, summary } = row;
                    const tone = eventTone(e);
                    const isOpen = expanded === key;
                    const isFresh = freshKeys.has(key);
                    const openResource = resolveLink(e);
                    const fullTime = formatEventFullTime(e.time, e.timeNano, lang);
                    const attrEntries = Object.entries(e.attributes);

                    return (
                      <Fragment key={key}>
                        <tr
                          className={`ev-row${isOpen ? " is-open" : ""}${isFresh ? " is-fresh" : ""}${tone === "danger" ? " is-danger" : ""}`}
                          onClick={() => setExpanded((cur) => (cur === key ? null : key))}
                        >
                          <td className="mono faint ev-time-cell">
                            <time
                              dateTime={new Date(e.time * 1000).toISOString()}
                              title={`${fullTime} (${formatRelative(e.time, lang)})`}
                            >
                              {formatEventTime(e.time, lang, nowDate)}
                            </time>
                          </td>
                          <td>
                            <span className={`ev-kind ev-kind-${e.kind}`}>
                              {t(`events.kinds.${e.kind}`, { defaultValue: e.kind })}
                            </span>
                          </td>
                          <td>
                            <span className={`ev-action${tone ? ` ev-tone-${tone}` : ""}`} title={e.action}>
                              {e.action}
                            </span>
                          </td>
                          <td className="ev-name-cell">
                            {openResource ? (
                              <button
                                type="button"
                                className="row-link mono ellipsis"
                                title={e.name}
                                onClick={(ev) => {
                                  ev.stopPropagation();
                                  openResource();
                                }}
                              >
                                {e.name}
                              </button>
                            ) : (
                              <span className="mono ellipsis ev-name-plain" title={e.name}>
                                {e.name}
                              </span>
                            )}
                          </td>
                          <td className="ev-details-cell">
                            {summary.length > 0 ? (
                              <div className="ev-summary">
                                {summary.map((part, idx) => (
                                  <span key={idx} className="ev-meta mono">
                                    {part}
                                  </span>
                                ))}
                              </div>
                            ) : (
                              <span className="faint">—</span>
                            )}
                          </td>
                          <td className="ev-expand-cell">
                            <button
                              type="button"
                              className="ev-chevron"
                              aria-expanded={isOpen}
                              aria-label={t("events.toggleDetails")}
                              onClick={(ev) => {
                                ev.stopPropagation();
                                setExpanded((cur) => (cur === key ? null : key));
                              }}
                            >
                              <Icon name="chevronDown" size={14} />
                            </button>
                          </td>
                        </tr>
                        {isOpen && (
                          <tr className="ev-detail-row">
                            <td colSpan={6}>
                              <div className="ev-inspector">
                                <div className="ev-inspector-head">
                                  <div className="ev-inspector-meta">
                                    <div>
                                      <span className="faint">{t("events.inspector.time")}</span>
                                      <span className="mono">
                                        {fullTime} · {formatRelative(e.time, lang)}
                                      </span>
                                    </div>
                                    <div className="ev-actor-id">
                                      <span className="faint">{t("events.inspector.action")}</span>
                                      <code className="mono">{e.action}</code>
                                    </div>
                                    {e.actorId && (
                                      <div className="ev-actor-id">
                                        <span className="faint">{t("events.inspector.actorId")}</span>
                                        <code className="mono">{e.actorId}</code>
                                        <button
                                          type="button"
                                          className="btn btn-sm"
                                          onClick={() => copyText(`${key}-id`, e.actorId)}
                                        >
                                          <Icon name={copiedKey === `${key}-id` ? "check" : "copy"} size={12} />
                                          {copiedKey === `${key}-id` ? t("events.copied") : t("events.copyId")}
                                        </button>
                                      </div>
                                    )}
                                  </div>
                                  <div className="ev-inspector-actions">
                                    {openResource && (
                                      <button type="button" className="btn btn-sm btn-primary" onClick={openResource}>
                                        {t("events.openResource")}
                                      </button>
                                    )}
                                    <button
                                      type="button"
                                      className="btn btn-sm"
                                      onClick={() => copyText(`${key}-json`, JSON.stringify(e, null, 2))}
                                    >
                                      <Icon name={copiedKey === `${key}-json` ? "check" : "copy"} size={12} />
                                      {copiedKey === `${key}-json` ? t("events.copied") : t("events.copyJson")}
                                    </button>
                                  </div>
                                </div>
                                {attrEntries.length > 0 ? (
                                  <dl className="ev-attrs mono">
                                    {attrEntries.map(([k, v]) => (
                                      <Fragment key={k}>
                                        <dt>{k}</dt>
                                        <dd>{v}</dd>
                                      </Fragment>
                                    ))}
                                  </dl>
                                ) : (
                                  <p className="muted small ev-no-attrs">{t("events.inspector.noAttrs")}</p>
                                )}
                              </div>
                            </td>
                          </tr>
                        )}
                      </Fragment>
                    );
                  })}
                </tbody>
              </table>
            )}

            <div className="events-foot">
              {error ? (
                <span className="danger-text" role="alert" title={error.message}>
                  {t("events.pollError")}{" "}
                  <button type="button" className="link" onClick={() => void loadWindow(false)}>
                    {t("errors.retry")}
                  </button>
                </span>
              ) : follow ? (
                <span className="ok-text">● {t("events.streaming")}</span>
              ) : (
                <span>{t("events.paused")}</span>
              )}
              <span>
                {visible.length === items.length
                  ? t("events.countTotal", { count: items.length })
                  : t("events.countFiltered", { shown: visible.length, total: items.length })}
              </span>
              {stored && <span className="faint">{t("eventSource.limit")}</span>}
              {truncated && <span className="warn-text">{t("events.truncated")}</span>}
              <span className="spacer" />
              {lastUpdated && (
                <span className="faint">
                  {t("events.updatedAt", {
                    time: lastUpdated.toLocaleTimeString(lang, {
                      hour: "2-digit",
                      minute: "2-digit",
                      second: "2-digit",
                      hour12: false,
                    }),
                  })}
                </span>
              )}
            </div>
          </section>
        )}
      </div>
    </div>
  );
}

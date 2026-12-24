import "@xterm/xterm/css/xterm.css";

import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import { MAX_TERMINALS_PER_SERVER, terminalApi, type ExecTarget, type TerminalEvent } from "../api/terminal";
import type { CommandError, ServerId } from "../api/types";
import { onTabListKeyDown } from "../lib/tablist";
import { installMacImeBridge } from "../lib/terminalIme";
import { Icon } from "./Icon";

export interface TerminalTabItem {
  key: string;
  /** Number of an SSH shell, for its name. */
  num: number;
  /** Set for a container shell (docker exec). */
  exec?: ExecTarget & { name: string };
}

type Status = "connecting" | "open" | "ended";

interface Props {
  serverId: ServerId;
  address: string;
  production: boolean;
  connected: boolean;
  /** Shown (the selected server's panel); hidden panels keep their shells. */
  active: boolean;
  tabs: TerminalTabItem[];
  activeTabKey: string;
  onSelectTab: (tabKey: string) => void;
  onNewTab: () => void;
  onCloseTab: (tabKey: string) => void;
  onHide: () => void;
  onCloseAll: () => void;
}

const MIN_HEIGHT = 140;
const DEFAULT_HEIGHT = 320;
const HEIGHT_KEY = "nem.terminal.height";
const FONT_SIZE_KEY = "nem.terminal.fontSize";
const MIN_FONT_SIZE = 11;
const MAX_FONT_SIZE = 20;
const DEFAULT_FONT_SIZE = 13;

// Colours from tokens.css (xterm cannot read CSS variables).
const THEME = {
  background: "#0b0d11",
  foreground: "#e6e8eb",
  cursor: "#4c8dff",
  cursorAccent: "#0b0d11",
  selectionBackground: "#2f6feb66",
  scrollbarSliderBackground: "#2a303a",
  scrollbarSliderHoverBackground: "#3a4250",
  scrollbarSliderActiveBackground: "#4a5464",
  black: "#1a1e24",
  red: "#f47067",
  green: "#3fb950",
  yellow: "#e3a33b",
  blue: "#4c8dff",
  magenta: "#c297ff",
  cyan: "#39c5cf",
  white: "#c9ced6",
  brightBlack: "#6b7380",
  brightRed: "#ff8f87",
  brightGreen: "#56d364",
  brightYellow: "#f0b357",
  brightBlue: "#7db4ff",
  brightMagenta: "#d2b3ff",
  brightCyan: "#56d4dd",
  brightWhite: "#ffffff",
};

function readStoredNumber(key: string, fallback: number, min: number, max: number): number {
  try {
    const raw = window.localStorage.getItem(key);
    if (!raw) return fallback;
    const n = Number(raw);
    if (Number.isFinite(n)) return Math.min(max, Math.max(min, Math.round(n)));
  } catch {
    // Ignore storage access errors.
  }
  return fallback;
}

function writeStoredNumber(key: string, value: number) {
  try {
    window.localStorage.setItem(key, String(Math.round(value)));
  } catch {
    // Ignore storage access errors.
  }
}

interface SearchMatch {
  row: number;
  col: number;
  len: number;
}

interface CharPos {
  row: number;
  col: number;
  width: number;
}

/**
 * Finds all matches in the active terminal buffer, joining wrapped lines and
 * mapping UTF-16 offsets back to exact cell columns/widths (handles CJK/emoji).
 */
function findMatchesInBuffer(term: Terminal, query: string, caseSensitive: boolean): SearchMatch[] {
  if (!query) return [];
  const needle = caseSensitive ? query : query.toLowerCase();
  const buffer = term.buffer.active;
  const cell = buffer.getNullCell();
  const matches: SearchMatch[] = [];

  let row = 0;
  while (row < buffer.length) {
    // Group one logical line: starting row + any following wrapped rows.
    let endRow = row;
    while (endRow + 1 < buffer.length && buffer.getLine(endRow + 1)?.isWrapped) {
      endRow++;
    }

    let text = "";
    const positions: CharPos[] = [];
    for (let r = row; r <= endRow; r++) {
      const line = buffer.getLine(r);
      if (!line) continue;
      const limit = Math.min(line.length, term.cols);
      let effectiveEnd = limit;
      if (r === endRow) {
        // Trim trailing empty cells on the final physical row.
        while (effectiveEnd > 0) {
          const c = line.getCell(effectiveEnd - 1, cell);
          if (c && c.getChars() !== "") break;
          effectiveEnd--;
        }
      }
      for (let x = 0; x < effectiveEnd; x++) {
        const c = line.getCell(x, cell);
        if (!c) continue;
        const width = c.getWidth();
        // Width-0 cell is the trailing half of a wide (2-col) character.
        if (width === 0) continue;
        const ch = c.getChars() || " ";
        text += ch;
        for (let u = 0; u < ch.length; u++) {
          positions.push({ row: r, col: x, width: u === 0 ? width : 0 });
        }
      }
    }

    if (text.length >= needle.length) {
      const hay = caseSensitive ? text : text.toLowerCase();
      let idx = hay.indexOf(needle, 0);
      while (idx !== -1) {
        const start = positions[idx];
        let cellLen = 0;
        for (let k = idx; k < idx + needle.length && k < positions.length; k++) {
          cellLen += positions[k].width;
        }
        if (start && cellLen > 0) {
          matches.push({ row: start.row, col: start.col, len: cellLen });
        }
        idx = hay.indexOf(needle, idx + Math.max(1, needle.length));
      }
    }

    row = endRow + 1;
  }
  return matches;
}

interface SessionHandle {
  restart: () => void;
  clear: () => void;
  focus: () => void;
  fit: () => void;
  getTerminal: () => Terminal | null;
}

interface SessionProps {
  serverId: ServerId;
  /** Fixed for the life of the tab. */
  exec?: TerminalTabItem["exec"];
  active: boolean;
  fontSize: number;
  onStatusChange: (status: Status) => void;
  onRequestFind: () => void;
  onZoom: (delta: number | "reset") => void;
}

const isMac = typeof navigator !== "undefined" && navigator.userAgent.includes("Mac");

const TerminalSession = forwardRef<SessionHandle, SessionProps>(function TerminalSession(
  { serverId, exec, active, fontSize, onStatusChange, onRequestFind, onZoom },
  ref,
) {
  const { t } = useTranslation();
  const hostRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  /** Id of the live shell; null while connecting or after it ended. */
  const idRef = useRef<string | null>(null);
  /** Bumped on every (re)connect so late events of an old shell are dropped. */
  const genRef = useRef(0);
  const activeRef = useRef(active);
  activeRef.current = active;
  const fontSizeRef = useRef(fontSize);
  fontSizeRef.current = fontSize;

  const execRef = useRef(exec);

  // Read callbacks/translations through refs so updates never restart the shell.
  const tRef = useRef(t);
  tRef.current = t;
  const statusCbRef = useRef(onStatusChange);
  statusCbRef.current = onStatusChange;
  const findCbRef = useRef(onRequestFind);
  findCbRef.current = onRequestFind;
  const zoomCbRef = useRef(onZoom);
  zoomCbRef.current = onZoom;

  const statusRef = useRef<Status>("connecting");
  const setStatus = useCallback((next: Status) => {
    statusRef.current = next;
    statusCbRef.current(next);
  }, []);

  const connect = useCallback(() => {
    const t = tRef.current;
    const term = termRef.current;
    if (!term) return;
    const gen = ++genRef.current;
    idRef.current = null;
    setStatus("connecting");
    const note = (text: string) => term.write(`\r\n\x1b[2m${text}\x1b[0m\r\n`);
    const onEvent = (e: TerminalEvent) => {
      if (gen !== genRef.current) return;
      switch (e.kind) {
        case "output":
          term.write(e.data);
          break;
        case "exit":
          note(
            e.signal
              ? t("terminal.killed", { signal: e.signal })
              : t("terminal.exited", { code: e.code ?? "?" }),
          );
          break;
        case "error":
          note(e.message);
          break;
        case "closed":
          idRef.current = null;
          setStatus("ended");
          note(t("terminal.closedNote"));
          break;
      }
    };
    const e = execRef.current;
    const target = e ? { container: e.container, shell: e.shell, user: e.user } : null;
    const openedCols = term.cols;
    const openedRows = term.rows;
    terminalApi
      .open(serverId, target, openedCols, openedRows, onEvent)
      .then((id) => {
        if (gen !== genRef.current) {
          void terminalApi.close(id);
          return;
        }
        idRef.current = id;
        if (statusRef.current === "connecting") setStatus("open");
        if (term.cols !== openedCols || term.rows !== openedRows) {
          void terminalApi.resize(id, term.cols, term.rows).catch(() => {});
        }
      })
      .catch((err: Partial<CommandError>) => {
        if (gen !== genRef.current) return;
        setStatus("ended");
        const key = `errors.${err.code}`;
        const known = err.code && t(key) !== key ? t(key) : null;
        // Docker's own words say which container and why.
        const detail = err.code?.startsWith("docker") ? err.message : undefined;
        note(known ? [known, detail].filter(Boolean).join(" ") : (err.message ?? String(err)));
      });
  }, [serverId, setStatus]);

  useImperativeHandle(
    ref,
    () => ({
      restart() {
        const term = termRef.current;
        if (!term) return;
        term.reset();
        connect();
        term.focus();
      },
      clear() {
        const term = termRef.current;
        if (!term) return;
        term.clear();
        term.focus();
      },
      focus() {
        const host = hostRef.current;
        if (host && host.clientWidth > 0 && host.clientHeight > 0) {
          fitRef.current?.fit();
        }
        termRef.current?.focus();
      },
      fit() {
        const host = hostRef.current;
        if (host && host.clientWidth > 0 && host.clientHeight > 0) {
          fitRef.current?.fit();
        }
      },
      getTerminal: () => termRef.current,
    }),
    [connect],
  );

  // One xterm per tab; the shell inside it can be restarted.
  useEffect(() => {
    const host = hostRef.current!;
    const term = new Terminal({
      fontFamily: '"JetBrains Mono", ui-monospace, "SF Mono", Consolas, monospace',
      fontSize: fontSizeRef.current,
      lineHeight: 1.15,
      cursorBlink: true,
      scrollback: 5000,
      theme: THEME,
      macOptionIsMeta: true,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    termRef.current = term;
    fitRef.current = fit;

    term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown") return true;
      const lower = e.key.toLowerCase();

      // Let the app-level toggle shortcut (Ctrl+`) and Cmd+K bubble up.
      if (e.ctrlKey && !e.metaKey && !e.altKey && (e.key === "`" || e.code === "Backquote")) {
        return false;
      }
      if (e.metaKey && !e.ctrlKey && !e.altKey && lower === "k") {
        return false;
      }

      // Find in terminal buffer: Cmd+F (Mac) or Ctrl+Shift+F (Windows/Linux).
      if (
        (isMac && e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey && lower === "f") ||
        (!isMac && e.ctrlKey && e.shiftKey && !e.altKey && lower === "f")
      ) {
        e.preventDefault();
        findCbRef.current();
        return false;
      }

      // Copy selection without interrupting the shell: Cmd+C (Mac) or Ctrl+Shift+C.
      const isCopy =
        (isMac && e.metaKey && !e.ctrlKey && !e.shiftKey && lower === "c") ||
        (!isMac && e.ctrlKey && e.shiftKey && lower === "c");
      if (isCopy && term.hasSelection()) {
        e.preventDefault();
        void navigator.clipboard?.writeText(term.getSelection()).catch(() => {});
        return false;
      }

      // Paste on Windows/Linux with Ctrl+Shift+V (Mac Cmd+V is handled natively).
      if (!isMac && e.ctrlKey && e.shiftKey && lower === "v") {
        e.preventDefault();
        void navigator.clipboard
          ?.readText()
          .then((text) => {
            if (text) term.paste(text);
          })
          .catch(() => {});
        return false;
      }

      // Font zoom: Cmd + =/-/0 (Mac) or Ctrl+Shift + =/-/0 (Windows/Linux).
      const zoomMod = isMac ? e.metaKey && !e.ctrlKey && !e.altKey : e.ctrlKey && e.shiftKey && !e.altKey;
      if (zoomMod) {
        if (e.key === "=" || e.key === "+") {
          e.preventDefault();
          zoomCbRef.current(1);
          return false;
        }
        if (e.key === "-" || e.key === "_") {
          e.preventDefault();
          zoomCbRef.current(-1);
          return false;
        }
        if (e.key === "0" || e.key === ")") {
          e.preventDefault();
          zoomCbRef.current("reset");
          return false;
        }
      }

      return true;
    });

    const input = term.onData((data) => {
      const id = idRef.current;
      if (id) void terminalApi.input(id, data).catch(() => {});
    });
    let resizeTimer: number | undefined;
    const resize = term.onResize(({ cols, rows }) => {
      window.clearTimeout(resizeTimer);
      resizeTimer = window.setTimeout(() => {
        const id = idRef.current;
        if (id) void terminalApi.resize(id, cols, rows).catch(() => {});
      }, 80);
    });
    // Hidden panes have no size: fit only when visible.
    const observer = new ResizeObserver(() => {
      if (host.clientWidth > 0 && host.clientHeight > 0) fit.fit();
    });

    let disposed = false;
    let disposeIme: (() => void) | undefined;
    // Measure cells with the real font, not a fallback.
    void document.fonts.load(`${fontSizeRef.current}px "JetBrains Mono"`).finally(() => {
      if (disposed) return;
      term.open(host);
      if (isMac) disposeIme = installMacImeBridge(host, term);
      if (host.clientWidth > 0 && host.clientHeight > 0) fit.fit();
      observer.observe(host);
      if (activeRef.current) term.focus();
      connect();
    });

    return () => {
      disposed = true;
      genRef.current++;
      const id = idRef.current;
      idRef.current = null;
      if (id) void terminalApi.close(id);
      window.clearTimeout(resizeTimer);
      disposeIme?.();
      observer.disconnect();
      input.dispose();
      resize.dispose();
      term.dispose();
      termRef.current = null;
      fitRef.current = null;
    };
  }, [connect]);

  // Refit and focus when this tab becomes visible.
  useEffect(() => {
    if (!active) return;
    const frame = window.requestAnimationFrame(() => {
      const host = hostRef.current;
      if (host && host.clientWidth > 0 && host.clientHeight > 0) {
        fitRef.current?.fit();
      }
      termRef.current?.focus();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [active]);

  // Apply font size changes live without restarting the shell.
  useEffect(() => {
    const term = termRef.current;
    if (!term || term.options.fontSize === fontSize) return;
    term.options.fontSize = fontSize;
    const host = hostRef.current;
    if (host && host.clientWidth > 0 && host.clientHeight > 0) {
      fitRef.current?.fit();
    }
  }, [fontSize]);

  return <div className="terminal-host" ref={hostRef} hidden={!active} />;
});

export function TerminalPanel({
  serverId,
  address,
  production,
  connected,
  active,
  tabs,
  activeTabKey,
  onSelectTab,
  onNewTab,
  onCloseTab,
  onHide,
  onCloseAll,
}: Props) {
  const { t } = useTranslation();
  const panelRef = useRef<HTMLElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const sessionRefs = useRef<Map<string, SessionHandle>>(new Map());
  const [statuses, setStatuses] = useState<Record<string, Status>>({});
  const [height, setHeight] = useState(() =>
    readStoredNumber(HEIGHT_KEY, DEFAULT_HEIGHT, MIN_HEIGHT, 900),
  );
  const [maximized, setMaximized] = useState(false);
  const [fontSize, setFontSize] = useState(() =>
    readStoredNumber(FONT_SIZE_KEY, DEFAULT_FONT_SIZE, MIN_FONT_SIZE, MAX_FONT_SIZE),
  );

  // Inline buffer search state.
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [searchCase, setSearchCase] = useState(false);
  const [matchIdx, setMatchIdx] = useState(-1);
  const [matchCount, setMatchCount] = useState(0);

  const activeTab = tabs.find((x) => x.key === activeTabKey) ?? tabs[0];
  const currentTabKey = activeTab?.key ?? "";
  const location = activeTab?.exec
    ? `${activeTab.exec.user ? `${activeTab.exec.user}@` : ""}${activeTab.exec.name} · ${address}`
    : address;
  const activeStatus: Status = statuses[currentTabKey] ?? "connecting";

  // Prune stale status entries when tabs close.
  useEffect(() => {
    setStatuses((prev) => {
      const keys = new Set(tabs.map((x) => x.key));
      let changed = false;
      const next: Record<string, Status> = {};
      for (const [k, v] of Object.entries(prev)) {
        if (keys.has(k)) next[k] = v;
        else changed = true;
      }
      return changed ? next : prev;
    });
  }, [tabs]);

  // Container names make long tabs: keep the active one in sight.
  useEffect(() => {
    if (!active) return;
    panelRef.current
      ?.querySelector(".terminal-tab.active")
      ?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active, currentTabKey, tabs.length]);

  // Refit active terminal after maximize toggle.
  useEffect(() => {
    if (!active) return;
    const frame = window.requestAnimationFrame(() => {
      sessionRefs.current.get(currentTabKey)?.fit();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [maximized, active, currentTabKey]);

  const handleStatusChange = useCallback((tabKey: string, next: Status) => {
    setStatuses((prev) => (prev[tabKey] === next ? prev : { ...prev, [tabKey]: next }));
  }, []);

  const handleZoom = useCallback((delta: number | "reset") => {
    setFontSize((prev) => {
      const next =
        delta === "reset"
          ? DEFAULT_FONT_SIZE
          : Math.min(MAX_FONT_SIZE, Math.max(MIN_FONT_SIZE, prev + delta));
      writeStoredNumber(FONT_SIZE_KEY, next);
      return next;
    });
  }, []);

  const runSearch = useCallback(
    (query: string, caseSensitive: boolean, step: 0 | 1 | -1) => {
      const term = sessionRefs.current.get(currentTabKey)?.getTerminal();
      if (!term || !query) {
        term?.clearSelection();
        setMatchCount(0);
        setMatchIdx(-1);
        return;
      }
      const matches = findMatchesInBuffer(term, query, caseSensitive);
      setMatchCount(matches.length);
      if (matches.length === 0) {
        term.clearSelection();
        setMatchIdx(-1);
        return;
      }
      let nextIdx: number;
      if (step === 0) {
        nextIdx = matches.length - 1;
      } else if (matchIdx < 0 || matchIdx >= matches.length) {
        nextIdx = step > 0 ? 0 : matches.length - 1;
      } else {
        nextIdx = (matchIdx + step + matches.length) % matches.length;
      }
      const hit = matches[nextIdx];
      setMatchIdx(nextIdx);
      term.select(hit.col, hit.row, hit.len);
      term.scrollToLine(Math.max(0, hit.row - Math.floor(term.rows / 3)));
    },
    [currentTabKey, matchIdx],
  );

  // Re-run search automatically when query, case toggle, or active tab changes.
  useEffect(() => {
    if (!searchOpen) return;
    const term = sessionRefs.current.get(currentTabKey)?.getTerminal();
    if (!term || !searchQuery) {
      term?.clearSelection();
      setMatchCount(0);
      setMatchIdx(-1);
      return;
    }
    const matches = findMatchesInBuffer(term, searchQuery, searchCase);
    setMatchCount(matches.length);
    if (matches.length === 0) {
      term.clearSelection();
      setMatchIdx(-1);
      return;
    }
    const idx = matches.length - 1;
    const hit = matches[idx];
    setMatchIdx(idx);
    term.select(hit.col, hit.row, hit.len);
    term.scrollToLine(Math.max(0, hit.row - Math.floor(term.rows / 3)));
  }, [searchOpen, searchQuery, searchCase, currentTabKey]);

  const openSearch = useCallback(() => {
    setSearchOpen(true);
    window.requestAnimationFrame(() => {
      searchInputRef.current?.focus();
      searchInputRef.current?.select();
    });
  }, []);

  const closeSearch = useCallback(() => {
    setSearchOpen(false);
    sessionRefs.current.get(currentTabKey)?.getTerminal()?.clearSelection();
    sessionRefs.current.get(currentTabKey)?.focus();
  }, [currentTabKey]);

  const startDrag = (e: React.PointerEvent<HTMLDivElement>) => {
    e.preventDefault();
    if (maximized) setMaximized(false);
    const parentHeight = panelRef.current?.parentElement?.clientHeight ?? window.innerHeight;
    const startY = e.clientY;
    const startHeight = panelRef.current?.getBoundingClientRect().height ?? height;
    const max = Math.max(MIN_HEIGHT, parentHeight - 120);
    const prevSelect = document.body.style.userSelect;
    document.body.style.userSelect = "none";
    let latest = startHeight;

    const move = (ev: PointerEvent) => {
      latest = Math.min(max, Math.max(MIN_HEIGHT, startHeight + startY - ev.clientY));
      setHeight(latest);
    };
    const cleanup = () => {
      document.body.style.userSelect = prevSelect;
      writeStoredNumber(HEIGHT_KEY, latest);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", cleanup);
      window.removeEventListener("pointercancel", cleanup);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", cleanup);
    window.addEventListener("pointercancel", cleanup);
  };

  const onHandleKey = (e: React.KeyboardEvent) => {
    const step = e.shiftKey ? 80 : 20;
    const parentHeight = panelRef.current?.parentElement?.clientHeight ?? window.innerHeight;
    const max = Math.max(MIN_HEIGHT, parentHeight - 120);
    if (e.key === "ArrowUp") {
      if (maximized) setMaximized(false);
      setHeight((h) => {
        const next = Math.min(max, Math.min(h, max) + step);
        writeStoredNumber(HEIGHT_KEY, next);
        return next;
      });
    } else if (e.key === "ArrowDown") {
      if (maximized) setMaximized(false);
      setHeight((h) => {
        const next = Math.max(MIN_HEIGHT, Math.min(h, max) - step);
        writeStoredNumber(HEIGHT_KEY, next);
        return next;
      });
    } else {
      return;
    }
    e.preventDefault();
  };

  const atLimit = tabs.length >= MAX_TERMINALS_PER_SERVER;

  return (
    <section
      ref={panelRef}
      className={`terminal-panel${maximized ? " maximized" : ""}`}
      style={maximized ? undefined : { height }}
      hidden={!active}
      aria-label={t("server.terminal")}
    >
      <div
        className="terminal-resize"
        role="separator"
        aria-orientation="horizontal"
        aria-label={t("terminal.resize")}
        aria-valuenow={Math.round(height)}
        aria-valuemin={MIN_HEIGHT}
        tabIndex={0}
        onPointerDown={startDrag}
        onDoubleClick={() => setMaximized((m) => !m)}
        onKeyDown={onHandleKey}
      />
      <div className="terminal-bar">
        <div
          className="terminal-tabs"
          role="tablist"
          aria-label={t("terminal.tabsLabel")}
          onKeyDown={(e) =>
            onTabListKeyDown(
              e,
              tabs.map((x) => x.key),
              currentTabKey,
              onSelectTab,
            )
          }
        >
          {tabs.map((tab) => {
            const st = statuses[tab.key] ?? "connecting";
            const selected = tab.key === currentTabKey;
            return (
              <div
                key={tab.key}
                className={`terminal-tab${selected ? " active" : ""}`}
                role="presentation"
              >
                <button
                  type="button"
                  role="tab"
                  className="terminal-tab-btn"
                  aria-selected={selected}
                  title={tab.exec ? t("exec.tabTitle", { name: tab.exec.name }) : undefined}
                  tabIndex={selected ? 0 : -1}
                  onClick={() => onSelectTab(tab.key)}
                >
                  <span
                    className={`terminal-dot ${st}`}
                    aria-label={t(`terminal.status.${st}`)}
                  />
                  <span className="terminal-tab-name">
                    {tab.exec ? tab.exec.name : t("terminal.tabName", { n: tab.num })}
                  </span>
                </button>
                <button
                  type="button"
                  className="terminal-tab-close"
                  title={t("terminal.closeTab")}
                  aria-label={t("terminal.closeTab")}
                  onClick={(e) => {
                    e.stopPropagation();
                    onCloseTab(tab.key);
                  }}
                >
                  <Icon name="close" size={11} />
                </button>
              </div>
            );
          })}
          <button
            type="button"
            className="btn btn-icon terminal-add-tab"
            disabled={atLimit || !connected}
            title={atLimit ? t("errors.terminalLimit") : t("terminal.newTab")}
            aria-label={t("terminal.newTab")}
            onClick={onNewTab}
          >
            <Icon name="plus" size={13} />
          </button>
        </div>

        <span className="mono faint terminal-address" title={location}>
          {location}
        </span>
        {production && <span className="tag-prod">{t("server.production")}</span>}
        <span className={`terminal-status ${activeStatus}`} role="status">
          {t(`terminal.status.${activeStatus}`)}
        </span>
        <span className="spacer" />

        {activeStatus === "ended" && connected && (
          <button
            className="btn btn-sm"
            type="button"
            onClick={() => sessionRefs.current.get(currentTabKey)?.restart()}
          >
            <Icon name="refresh" size={12} />
            {t("terminal.reconnect")}
          </button>
        )}
        <button
          className={`btn btn-sm btn-square${searchOpen ? " active" : ""}`}
          type="button"
          title={t("terminal.search")}
          aria-label={t("terminal.search")}
          aria-pressed={searchOpen}
          onClick={() => (searchOpen ? closeSearch() : openSearch())}
        >
          <Icon name="search" size={13} />
        </button>
        <button
          className="btn btn-sm btn-square"
          type="button"
          title={t("terminal.clear")}
          aria-label={t("terminal.clear")}
          onClick={() => sessionRefs.current.get(currentTabKey)?.clear()}
        >
          <Icon name="clear" size={13} />
        </button>
        <button
          className={`btn btn-sm btn-square${maximized ? " active" : ""}`}
          type="button"
          title={maximized ? t("terminal.restore") : t("terminal.maximize")}
          aria-label={maximized ? t("terminal.restore") : t("terminal.maximize")}
          aria-pressed={maximized}
          onClick={() => setMaximized((m) => !m)}
        >
          <Icon name={maximized ? "minimize" : "maximize"} size={13} />
        </button>
        <button
          className="btn btn-sm btn-square"
          type="button"
          title={t("terminal.hide")}
          aria-label={t("terminal.hide")}
          onClick={onHide}
        >
          <Icon name="chevronDown" size={14} />
        </button>
        <button
          className="btn btn-sm btn-square"
          type="button"
          title={tabs.length > 1 ? t("terminal.closeAll") : t("terminal.close")}
          aria-label={tabs.length > 1 ? t("terminal.closeAll") : t("terminal.close")}
          onClick={onCloseAll}
        >
          <Icon name="close" size={14} />
        </button>
      </div>

      {searchOpen && (
        <div className="terminal-search" role="search">
          <Icon name="search" size={13} />
          <input
            ref={searchInputRef}
            type="text"
            className="terminal-search-input"
            placeholder={t("terminal.searchPlaceholder")}
            aria-label={t("terminal.search")}
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                closeSearch();
              } else if (e.key === "Enter") {
                e.preventDefault();
                runSearch(searchQuery, searchCase, e.shiftKey ? -1 : 1);
              }
            }}
          />
          {searchQuery && (
            <span className="terminal-search-count mono faint">
              {matchCount > 0 ? `${matchIdx + 1}/${matchCount}` : t("terminal.searchEmpty")}
            </span>
          )}
          <button
            type="button"
            className={`btn btn-sm terminal-search-case${searchCase ? " active" : ""}`}
            aria-pressed={searchCase}
            title={t("terminal.searchCase")}
            onClick={() => setSearchCase((c) => !c)}
          >
            Aa
          </button>
          <button
            type="button"
            className="btn btn-icon"
            disabled={!searchQuery}
            title={t("terminal.searchPrev")}
            aria-label={t("terminal.searchPrev")}
            onClick={() => runSearch(searchQuery, searchCase, -1)}
          >
            <Icon name="chevronUp" size={13} />
          </button>
          <button
            type="button"
            className="btn btn-icon"
            disabled={!searchQuery}
            title={t("terminal.searchNext")}
            aria-label={t("terminal.searchNext")}
            onClick={() => runSearch(searchQuery, searchCase, 1)}
          >
            <Icon name="chevronDown" size={13} />
          </button>
          <button
            type="button"
            className="btn btn-icon"
            title={t("terminal.searchClose")}
            aria-label={t("terminal.searchClose")}
            onClick={closeSearch}
          >
            <Icon name="close" size={13} />
          </button>
        </div>
      )}

      <div
        className="terminal-panes"
        onMouseDown={(e) => {
          if (e.target === e.currentTarget) {
            e.preventDefault();
            sessionRefs.current.get(currentTabKey)?.focus();
          }
        }}
      >
        {tabs.map((tab) => (
          <TerminalSession
            key={tab.key}
            ref={(handle) => {
              if (handle) sessionRefs.current.set(tab.key, handle);
              else sessionRefs.current.delete(tab.key);
            }}
            serverId={serverId}
            exec={tab.exec}
            active={active && tab.key === currentTabKey}
            fontSize={fontSize}
            onStatusChange={(st) => handleStatusChange(tab.key, st)}
            onRequestFind={openSearch}
            onZoom={handleZoom}
          />
        ))}
      </div>
    </section>
  );
}

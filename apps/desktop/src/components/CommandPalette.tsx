import { useQuery } from "@tanstack/react-query";
import { useDeferredValue, useEffect, useId, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import { MAX_TERMINALS_PER_SERVER } from "../api/terminal";
import type {
  ConnectionState,
  ContainerGroup,
  ContainerState,
  ContainerSummary,
  NetworkSummary,
  ServerId,
  ServerListItem,
  ServerOverview,
  ServerProfile,
  VolumeSummary,
} from "../api/types";
import { LANGUAGES } from "../i18n";
import { formatBytes } from "../lib/format";
import { imageRows, shortImageId } from "../lib/images";
import type { Stack } from "./ComposeView";
import { Icon } from "./Icon";
import { useModal } from "./Modal";
import type { Tab } from "./ResourceTabs";
import { ConnectionDot, ContainerDot } from "./Status";

interface Props {
  servers: ServerListItem[];
  currentServer: ServerOverview | undefined;
  connected: boolean;
  groups: ContainerGroup[] | undefined;
  stacks: Stack[];
  volumes: VolumeSummary[] | undefined;
  networks: NetworkSummary[] | undefined;
  terminalShown: boolean;
  terminalCount: number;
  onClose: () => void;
  onSelectServer: (id: ServerId) => void;
  onOpenTab: (tab: Tab) => void;
  onOpenContainer: (id: string) => void;
  onOpenImage: (id: string) => void;
  onOpenVolume: (name: string) => void;
  onOpenNetwork: (ref: string) => void;
  onOpenStack: (name: string) => void;
  onAddServer: () => void;
  onEditServer: (profile: ServerProfile) => void;
  onConnect: (id: ServerId) => void;
  onDisconnect: (id: ServerId) => void;
  onToggleTerminal: () => void;
  onExec: (c: { id: string; name: string }) => void;
  onNewTerminalTab: () => void;
  onRun: () => void;
  onForwards: () => void;
}

type GroupKey =
  | "servers"
  | "containers"
  | "compose"
  | "images"
  | "volumes"
  | "networks"
  | "tabs"
  | "actions";

type LeadVisual =
  | { kind: "conn"; connection: ConnectionState }
  | { kind: "container"; state: ContainerState; exitCode: number | null }
  | { kind: "icon"; name: "plus" | "edit" | "power" | "terminal" | "play" };

type PaletteAction =
  | { kind: "server"; id: ServerId }
  | { kind: "container"; id: string }
  | { kind: "stack"; name: string }
  | { kind: "image"; id: string }
  | { kind: "volume"; name: string }
  | { kind: "network"; ref: string }
  | { kind: "tab"; tab: Tab }
  | { kind: "addServer" }
  | { kind: "editServer"; profile: ServerProfile }
  | { kind: "connect"; id: ServerId }
  | { kind: "disconnect"; id: ServerId }
  | { kind: "toggleTerminal" }
  | { kind: "exec"; id: string; name: string }
  | { kind: "newTerminalTab" }
  | { kind: "run" }
  | { kind: "forwards" }
  | { kind: "language"; code: string };

interface PaletteItem {
  id: string;
  group: GroupKey;
  title: string;
  subtitle?: string;
  meta?: string;
  monoTitle?: boolean;
  badge?: string;
  lead?: LeadVisual;
  defaultVisible?: boolean;
  /** Pre-normalized strings so per-keystroke filtering never re-runs NFD/regex. */
  normTitle: string;
  normSub: string;
  haystack: string;
  action: PaletteAction;
}

const GROUP_ORDER: GroupKey[] = [
  "servers",
  "containers",
  "compose",
  "images",
  "volumes",
  "networks",
  "tabs",
  "actions",
];

const NAV_TABS: Tab[] = ["overview", "containers", "images", "volumes", "networks", "compose"];

/** Keep the DOM small when a short query matches hundreds of items on a busy host. */
const MAX_PER_GROUP = 15;

function normalize(s: string): string {
  return s
    .toLowerCase()
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .replace(/đ/g, "d");
}

function makeItem(
  base: Omit<PaletteItem, "normTitle" | "normSub" | "haystack"> & { keywords?: string },
): PaletteItem {
  const { keywords, ...rest } = base;
  const normTitle = normalize(rest.title);
  const normSub = rest.subtitle ? normalize(rest.subtitle) : "";
  const normKw = keywords ? normalize(keywords) : "";
  const haystack = normSub
    ? normKw
      ? `${normTitle} ${normSub} ${normKw}`
      : `${normTitle} ${normSub}`
    : normKw
      ? `${normTitle} ${normKw}`
      : normTitle;
  return { ...rest, normTitle, normSub, haystack };
}

function matchScore(item: PaletteItem, rawQuery: string, tokens: string[]): number {
  for (let i = 0; i < tokens.length; i++) {
    if (!item.haystack.includes(tokens[i])) return 0;
  }

  if (item.normTitle === rawQuery) return 100;
  if (item.normTitle.startsWith(rawQuery)) return 85;
  if (item.normTitle.includes(rawQuery)) return 70;
  if (tokens.length > 1 && tokens.every((tok) => item.normTitle.includes(tok))) return 55;
  if (item.normSub && item.normSub.includes(rawQuery)) return 30;
  return 15;
}

function compareAscii(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

function containerStateText(t: ReturnType<typeof useTranslation>["t"], c: ContainerSummary): string {
  if (c.state === "exited") {
    return c.exitCode != null
      ? t("state.exited", { code: c.exitCode })
      : t("state.exitedNoCode");
  }
  return t(`state.${c.state}`);
}

function renderLead(lead: LeadVisual | undefined) {
  if (!lead) return <span className="cmdk-bullet" />;
  switch (lead.kind) {
    case "conn":
      return <ConnectionDot connection={lead.connection} />;
    case "container":
      return <ContainerDot state={lead.state} exitCode={lead.exitCode} />;
    case "icon":
      return <Icon name={lead.name} size={14} />;
  }
}

export function CommandPalette({
  servers,
  currentServer,
  connected,
  groups,
  stacks,
  volumes,
  networks,
  terminalShown,
  terminalCount,
  onClose,
  onSelectServer,
  onOpenTab,
  onOpenContainer,
  onOpenImage,
  onOpenVolume,
  onOpenNetwork,
  onOpenStack,
  onAddServer,
  onEditServer,
  onConnect,
  onDisconnect,
  onToggleTerminal,
  onExec,
  onNewTerminalTab,
  onRun,
  onForwards,
}: Props) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? "vi";
  const uid = useId();
  const dialogRef = useModal();
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const backdropDown = useRef(false);
  const scrollPending = useRef(false);

  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);
  const [activeIdx, setActiveIdx] = useState(0);

  const serverId = currentServer?.profile.id ?? null;

  const images = useQuery({
    queryKey: ["images", serverId],
    queryFn: () => api.listImages(serverId!),
    enabled: serverId != null && connected,
    staleTime: 60_000,
  });

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  // Build searchable index purely from data (no callback props in deps).
  const allItems = useMemo<PaletteItem[]>(() => {
    const items: PaletteItem[] = [];

    // 1. Servers
    for (const s of servers) {
      const isCurrent = s.profile.id === serverId;
      const addr = `${s.profile.user}@${s.profile.host}:${s.profile.port}`;
      items.push(
        makeItem({
          id: `server:${s.profile.id}`,
          group: "servers",
          title: s.profile.name,
          subtitle: s.profile.group ? `${s.profile.group} · ${addr}` : addr,
          badge: isCurrent ? t("commandPalette.current") : undefined,
          meta:
            s.connection.state === "connected" && s.containerCount != null
              ? t("commandPalette.containerCount", { count: s.containerCount })
              : t(`conn.${s.connection.state}`),
          lead: { kind: "conn", connection: s.connection },
          keywords: `${s.profile.host} ${s.profile.group} ${s.profile.user} server`,
          defaultVisible: true,
          action: { kind: "server", id: s.profile.id },
        }),
      );
    }

    if (connected && currentServer) {
      // 2. Containers (running first so default list highlights active workloads)
      const containers = (groups ?? [])
        .flatMap((g) => g.containers)
        .sort((a, b) => {
          const ar = a.state === "running" ? 0 : 1;
          const br = b.state === "running" ? 0 : 1;
          if (ar !== br) return ar - br;
          return compareAscii(a.name, b.name);
        });

      containers.forEach((c, idx) => {
        const ports = c.ports
          .map((p) => (p.publicPort ? `${p.publicPort}:${p.privatePort}` : `${p.privatePort}`))
          .join(" ");
        const sub = c.compose?.project ? `${c.compose.project} · ${c.image}` : c.image;
        items.push(
          makeItem({
            id: `container:${c.id}`,
            group: "containers",
            title: c.name,
            subtitle: sub,
            monoTitle: true,
            meta: containerStateText(t, c),
            lead: { kind: "container", state: c.state, exitCode: c.exitCode },
            keywords: `${c.id} ${c.image} ${c.compose?.project ?? ""} ${c.compose?.service ?? ""} ${ports} container`,
            defaultVisible: idx < 5,
            action: { kind: "container", id: c.id },
          }),
        );
      });

      // 3. Compose stacks
      stacks.forEach((st, idx) => {
        let running = 0;
        const containerNames: string[] = [];
        for (const c of st.containers) {
          if (c.state === "running") running++;
          containerNames.push(c.name);
        }
        items.push(
          makeItem({
            id: `stack:${st.name}`,
            group: "compose",
            title: st.name,
            subtitle: st.project?.workingDir ?? undefined,
            monoTitle: true,
            meta: `${running}/${st.containers.length}`,
            keywords: `${st.name} ${st.project?.workingDir ?? ""} ${containerNames.join(" ")} compose stack`,
            defaultVisible: idx < 4,
            action: { kind: "stack", name: st.name },
          }),
        );
      });

      // 4. Images
      const imgList = imageRows(images.data ?? []);
      for (const row of imgList) {
        const shortId = shortImageId(row.image.id);
        const label =
          row.tag != null || row.repository ? row.ref : `<none> (${shortId})`;
        items.push(
          makeItem({
            id: `image:${row.key}`,
            group: "images",
            title: label,
            subtitle: shortId,
            monoTitle: true,
            meta: formatBytes(row.image.size, locale),
            keywords: `${row.ref} ${row.image.id} image`,
            defaultVisible: false,
            action: { kind: "image", id: row.image.id },
          }),
        );
      }

      // 5. Volumes
      for (const v of volumes ?? []) {
        items.push(
          makeItem({
            id: `volume:${v.name}`,
            group: "volumes",
            title: v.name,
            subtitle: v.composeProject ? `${v.composeProject} · ${v.driver}` : v.driver,
            monoTitle: true,
            keywords: `${v.name} ${v.driver} ${v.composeProject ?? ""} ${v.mountpoint} volume`,
            defaultVisible: false,
            action: { kind: "volume", name: v.name },
          }),
        );
      }

      // 6. Networks
      for (const n of networks ?? []) {
        const subnet = n.pools.find((p) => p.subnet)?.subnet;
        items.push(
          makeItem({
            id: `network:${n.id}`,
            group: "networks",
            title: n.name,
            subtitle: subnet ? `${n.driver} · ${subnet}` : n.driver,
            monoTitle: true,
            keywords: `${n.name} ${n.driver} ${n.id} ${n.composeProject ?? ""} ${subnet ?? ""} network`,
            defaultVisible: false,
            action: { kind: "network", ref: n.id },
          }),
        );
      }

      // 7. Navigation tabs
      for (const tab of NAV_TABS) {
        items.push(
          makeItem({
            id: `tab:${tab}`,
            group: "tabs",
            title: t(`tabs.${tab}`),
            keywords: `${tab} tab`,
            defaultVisible: true,
            action: { kind: "tab", tab },
          }),
        );
      }
    }

    // 8. Quick actions
    items.push(
      makeItem({
        id: "action:add-server",
        group: "actions",
        title: t("sidebar.addServer"),
        lead: { kind: "icon", name: "plus" },
        keywords: "add new server ssh them",
        defaultVisible: true,
        action: { kind: "addServer" },
      }),
    );

    items.push(
      makeItem({
        id: "action:forwards",
        group: "actions",
        title: t("sidebar.portForwards"),
        keywords: "port forward tunnel ssh local chuyen tiep cong",
        defaultVisible: true,
        action: { kind: "forwards" },
      }),
    );

    if (currentServer && !currentServer.builtin) {
      items.push(
        makeItem({
          id: "action:edit-server",
          group: "actions",
          title: t("commandPalette.editServer", { name: currentServer.profile.name }),
          lead: { kind: "icon", name: "edit" },
          keywords: `edit server ${currentServer.profile.name} sua`,
          defaultVisible: true,
          action: { kind: "editServer", profile: currentServer.profile },
        }),
      );
    }

    if (currentServer) {
      if (connected) {
        items.push(
          makeItem({
            id: "action:run",
            group: "actions",
            title: t("commandPalette.runContainer", { name: currentServer.profile.name }),
            lead: { kind: "icon", name: "play" },
            keywords: `docker run container create new ${currentServer.profile.name} chay tao moi`,
            defaultVisible: true,
            action: { kind: "run" },
          }),
          makeItem({
            id: "action:terminal",
            group: "actions",
            title: terminalShown
              ? t("commandPalette.hideTerminal", { name: currentServer.profile.name })
              : // Existing tabs are shown as they are, and may all be container shells.
                t(terminalCount > 0 ? "commandPalette.showTerminal" : "commandPalette.openTerminal", {
                  name: currentServer.profile.name,
                }),
            lead: { kind: "icon", name: "terminal" },
            meta: "Ctrl+`",
            keywords: `terminal ssh shell console bash ${currentServer.profile.name} mo dong`,
            defaultVisible: true,
            action: { kind: "toggleTerminal" },
          }),
        );
        if (terminalCount > 0 && terminalCount < MAX_TERMINALS_PER_SERVER) {
          items.push(
            makeItem({
              id: "action:new-terminal-tab",
              group: "actions",
              title: t("commandPalette.newTerminalTab", { name: currentServer.profile.name }),
              lead: { kind: "icon", name: "plus" },
              keywords: `new terminal tab ssh shell ${currentServer.profile.name} them`,
              defaultVisible: false,
              action: { kind: "newTerminalTab" },
            }),
          );
        }
        if (terminalCount < MAX_TERMINALS_PER_SERVER) {
          for (const c of (groups ?? []).flatMap((g) => g.containers)) {
            if (c.state !== "running") continue;
            items.push(
              makeItem({
                id: `action:exec:${c.id}`,
                group: "actions",
                title: t("commandPalette.execContainer", { name: c.name }),
                lead: { kind: "icon", name: "terminal" },
                keywords: `docker exec terminal shell console bash ${c.name} mo`,
                defaultVisible: false,
                action: { kind: "exec", id: c.id, name: c.name },
              }),
            );
          }
        }
        items.push(
          makeItem({
            id: "action:disconnect",
            group: "actions",
            title: t("commandPalette.disconnectServer", { name: currentServer.profile.name }),
            lead: { kind: "icon", name: "power" },
            keywords: `disconnect offline ${currentServer.profile.name} ngat ket noi`,
            defaultVisible: true,
            action: { kind: "disconnect", id: currentServer.profile.id },
          }),
        );
      } else {
        items.push(
          makeItem({
            id: "action:connect",
            group: "actions",
            title: t("commandPalette.connectServer", { name: currentServer.profile.name }),
            lead: { kind: "icon", name: "power" },
            keywords: `connect reconnect ${currentServer.profile.name} ket noi`,
            defaultVisible: true,
            action: { kind: "connect", id: currentServer.profile.id },
          }),
        );
      }
    }

    for (const lang of LANGUAGES) {
      if (lang.code === locale) continue;
      items.push(
        makeItem({
          id: `action:lang:${lang.code}`,
          group: "actions",
          title: t("commandPalette.switchLanguage", { language: lang.label }),
          keywords: `language locale ${lang.code} ${lang.label} ngon ngu`,
          defaultVisible: false,
          action: { kind: "language", code: lang.code },
        }),
      );
    }

    return items;
  }, [
    servers,
    serverId,
    connected,
    currentServer,
    groups,
    stacks,
    images.data,
    volumes,
    networks,
    terminalShown,
    terminalCount,
    t,
    locale,
  ]);

  const sections = useMemo(() => {
    const trimmed = normalize(deferredQuery.trim());
    const tokens = trimmed ? trimmed.split(/\s+/) : [];

    const byGroup = new Map<GroupKey, Array<{ item: PaletteItem; score: number }>>();
    for (const item of allItems) {
      if (!trimmed) {
        if (!item.defaultVisible) continue;
        let arr = byGroup.get(item.group);
        if (!arr) {
          arr = [];
          byGroup.set(item.group, arr);
        }
        arr.push({ item, score: 1 });
      } else {
        const score = matchScore(item, trimmed, tokens);
        if (score > 0) {
          let arr = byGroup.get(item.group);
          if (!arr) {
            arr = [];
            byGroup.set(item.group, arr);
          }
          arr.push({ item, score });
        }
      }
    }

    const result: Array<{ group: GroupKey; items: PaletteItem[]; hiddenCount: number }> = [];
    for (const group of GROUP_ORDER) {
      const entries = byGroup.get(group);
      if (!entries || entries.length === 0) continue;
      if (trimmed) {
        entries.sort((a, b) => b.score - a.score || compareAscii(a.item.normTitle, b.item.normTitle));
        const limited = entries.length > MAX_PER_GROUP ? entries.slice(0, MAX_PER_GROUP) : entries;
        result.push({
          group,
          items: limited.map((e) => e.item),
          hiddenCount: entries.length - limited.length,
        });
      } else {
        result.push({ group, items: entries.map((e) => e.item), hiddenCount: 0 });
      }
    }
    return result;
  }, [allItems, deferredQuery]);

  const flatItems = useMemo(() => sections.flatMap((s) => s.items), [sections]);
  const safeIdx = flatItems.length === 0 ? -1 : Math.min(activeIdx, flatItems.length - 1);

  useEffect(() => {
    if (!scrollPending.current || safeIdx < 0) return;
    scrollPending.current = false;
    const el = listRef.current?.querySelector<HTMLElement>(`[data-cmdk-idx="${safeIdx}"]`);
    el?.scrollIntoView({ block: "nearest" });
  }, [safeIdx]);

  const execute = (item: PaletteItem) => {
    onClose();
    const a = item.action;
    switch (a.kind) {
      case "server":
        onSelectServer(a.id);
        break;
      case "container":
        onOpenContainer(a.id);
        break;
      case "stack":
        onOpenStack(a.name);
        break;
      case "image":
        onOpenImage(a.id);
        break;
      case "volume":
        onOpenVolume(a.name);
        break;
      case "network":
        onOpenNetwork(a.ref);
        break;
      case "tab":
        onOpenTab(a.tab);
        break;
      case "addServer":
        onAddServer();
        break;
      case "editServer":
        onEditServer(a.profile);
        break;
      case "connect":
        onConnect(a.id);
        break;
      case "disconnect":
        onDisconnect(a.id);
        break;
      case "toggleTerminal":
        onToggleTerminal();
        break;
      case "exec":
        onExec({ id: a.id, name: a.name });
        break;
      case "newTerminalTab":
        onNewTerminalTab();
        break;
      case "run":
        onRun();
        break;
      case "forwards":
        onForwards();
        break;
      case "language":
        void i18n.changeLanguage(a.code);
        break;
    }
  };

  const onInputKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (flatItems.length > 0) {
        scrollPending.current = true;
        setActiveIdx((i) => (i + 1) % flatItems.length);
      }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (flatItems.length > 0) {
        scrollPending.current = true;
        setActiveIdx((i) => (i - 1 + flatItems.length) % flatItems.length);
      }
    } else if (e.key === "Enter") {
      if (safeIdx >= 0 && flatItems[safeIdx]) {
        e.preventDefault();
        execute(flatItems[safeIdx]);
      }
    }
  };

  const onListMouseMove = (e: React.MouseEvent<HTMLDivElement>) => {
    const btn = (e.target as HTMLElement).closest<HTMLElement>("[data-cmdk-idx]");
    if (!btn) return;
    const idx = Number(btn.dataset.cmdkIdx);
    if (!Number.isNaN(idx) && idx !== activeIdx) setActiveIdx(idx);
  };

  const activeItem = safeIdx >= 0 ? flatItems[safeIdx] : undefined;
  let runningIdx = 0;

  return (
    <dialog
      ref={dialogRef}
      className="dialog cmdk-dialog"
      aria-label={t("commandPalette.label")}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onMouseDown={(e) => {
        backdropDown.current = e.target === dialogRef.current;
      }}
      onClick={(e) => {
        if (backdropDown.current && e.target === dialogRef.current) onClose();
        backdropDown.current = false;
      }}
    >
      <div className="cmdk-shell">
        <div className="cmdk-input-row">
          <Icon name="search" size={16} />
          <input
            ref={inputRef}
            type="text"
            className="cmdk-input"
            role="combobox"
            aria-expanded="true"
            aria-autocomplete="list"
            aria-controls={`${uid}-list`}
            aria-activedescendant={activeItem ? `${uid}-opt-${safeIdx}` : undefined}
            aria-label={t("commandPalette.label")}
            placeholder={t("commandPalette.placeholder")}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIdx(0);
            }}
            onKeyDown={onInputKeyDown}
          />
          {query && (
            <button
              type="button"
              className="btn btn-icon cmdk-clear"
              aria-label={t("commandPalette.clear")}
              onClick={() => {
                setQuery("");
                setActiveIdx(0);
                inputRef.current?.focus();
              }}
            >
              <Icon name="close" size={14} />
            </button>
          )}
          <span className="kbd">Esc</span>
        </div>

        <div
          ref={listRef}
          id={`${uid}-list`}
          className="cmdk-list"
          role="listbox"
          aria-label={t("commandPalette.results")}
          onMouseMove={onListMouseMove}
        >
          {sections.length === 0 ? (
            <div className="cmdk-empty">
              {t("commandPalette.empty", { query: deferredQuery.trim() })}
            </div>
          ) : (
            sections.map((section) => (
              <div
                key={section.group}
                className="cmdk-group"
                role="group"
                aria-labelledby={`${uid}-grp-${section.group}`}
              >
                <div id={`${uid}-grp-${section.group}`} className="cmdk-group-title">
                  {t(`commandPalette.groups.${section.group}`)}
                </div>
                {section.items.map((item) => {
                  const idx = runningIdx++;
                  const active = idx === safeIdx;
                  return (
                    <button
                      key={item.id}
                      id={`${uid}-opt-${idx}`}
                      data-cmdk-idx={idx}
                      type="button"
                      role="option"
                      aria-selected={active}
                      className={active ? "cmdk-item is-active" : "cmdk-item"}
                      onClick={() => execute(item)}
                    >
                      <span className="cmdk-item-lead" aria-hidden="true">
                        {renderLead(item.lead)}
                      </span>
                      <span className="cmdk-item-text">
                        <span className={item.monoTitle ? "cmdk-item-title mono" : "cmdk-item-title"}>
                          {item.title}
                        </span>
                        {item.subtitle && (
                          <span className="cmdk-item-sub mono">{item.subtitle}</span>
                        )}
                      </span>
                      {item.badge && <span className="cmdk-badge">{item.badge}</span>}
                      {item.meta && <span className="cmdk-item-meta">{item.meta}</span>}
                    </button>
                  );
                })}
                {section.hiddenCount > 0 && (
                  <div className="cmdk-more">
                    {t("commandPalette.more", { count: section.hiddenCount })}
                  </div>
                )}
              </div>
            ))
          )}
        </div>

        <div className="cmdk-foot">
          <span>
            <span className="kbd">↑↓</span> {t("commandPalette.hintMove")}
          </span>
          <span>
            <span className="kbd">↵</span> {t("commandPalette.hintOpen")}
          </span>
          <span>
            <span className="kbd">Esc</span> {t("commandPalette.hintClose")}
          </span>
          {connected && images.isFetching && (
            <span className="cmdk-loading muted">{t("loading")}</span>
          )}
        </div>
      </div>
    </dialog>
  );
}

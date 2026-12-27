import { useIsMutating, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "./api/client";
import { MAX_TERMINALS_PER_SERVER, type ExecOptions } from "./api/terminal";
import type {
  ConnectionState,
  CommandError,
  ComposeProject,
  ServerId,
  ServerListItem,
  ServerOverview,
  ServerProfile,
} from "./api/types";
import { CommandPalette } from "./components/CommandPalette";
import { ComposeDetailView } from "./components/ComposeDetail";
import { ComposeView, type Stack } from "./components/ComposeView";
import { ContainerDetailView } from "./components/ContainerDetail";
import { ContainersView } from "./components/ContainersView";
import { EventsView } from "./components/EventsView";
import { ExecDialog } from "./components/ExecDialog";
import { ForwardsView } from "./components/ForwardsView";
import { ImageDetailView } from "./components/ImageDetail";
import { ImagesView } from "./components/ImagesView";
import { NetworkDetailView } from "./components/NetworkDetail";
import { NetworksView } from "./components/NetworksView";
import { OverviewView } from "./components/OverviewView";
import { ResourceTabs, type Tab } from "./components/ResourceTabs";
import { RUN_KEY, RunContainer } from "./components/RunContainer";
import { ServerDialog } from "./components/ServerDialog";
import { ServerHeader } from "./components/ServerHeader";
import { Sidebar } from "./components/Sidebar";
import { TransferBar } from "./components/TransferBar";
import { VolumeDetailView } from "./components/VolumeDetail";
import { VolumesView } from "./components/VolumesView";
import { projectOf } from "./lib/compose";

import type { TerminalTabItem } from "./components/TerminalPanel";

// xterm is large: load it with the first terminal.
const TerminalPanel = lazy(() =>
  import("./components/TerminalPanel").then((m) => ({ default: m.TerminalPanel })),
);

interface ServerTerminals {
  id: ServerId;
  shown: boolean;
  tabs: TerminalTabItem[];
  activeTabKey: string;
  nextNum: number;
}

type DialogState = { mode: "add" } | { mode: "edit"; profile: ServerProfile } | null;

const EMPTY_SERVERS: ServerListItem[] = [];

export function App() {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [selected, setSelected] = useState<ServerId | null>(null);
  const [tab, setTabState] = useState<Tab>("overview");
  /** Container opened from the list (its page replaces the list). */
  const [openContainer, setOpenContainer] = useState<string | null>(null);
  /** Image opened from the Images list. */
  const [openImage, setOpenImage] = useState<string | null>(null);
  /** Volume opened from the Volumes list (by name). */
  const [openVolume, setOpenVolume] = useState<string | null>(null);
  /** Network opened from the Networks list (id, or name from a container). */
  const [openNetwork, setOpenNetwork] = useState<string | null>(null);
  /** Compose project opened from the Compose list (by name). */
  const [openStack, setOpenStack] = useState<string | null>(null);
  /** The Port forwarding page, which covers all servers, is shown. */
  const [forwardsShown, setForwardsShown] = useState(false);
  const setTab = (next: Tab) => {
    setForwardsShown(false);
    setTabState(next);
    setOpenContainer(null);
    setOpenImage(null);
    setOpenVolume(null);
    setOpenNetwork(null);
    setOpenStack(null);
  };
  const showContainer = (id: string) => {
    setTab("containers");
    setOpenContainer(id);
  };
  const showImage = (id: string) => {
    setTab("images");
    setOpenImage(id);
  };
  const showVolume = (name: string) => {
    setTab("volumes");
    setOpenVolume(name);
  };
  const showNetwork = (ref: string) => {
    setTab("networks");
    setOpenNetwork(ref);
  };
  const showStack = (name: string) => {
    setTab("compose");
    setOpenStack(name);
  };
  const [dialog, setDialog] = useState<DialogState>(null);
  /** Container whose shell and user are being chosen. */
  const [execDialog, setExecDialog] = useState<{ id: string; name: string } | null>(null);
  /** The Run container form; `hidden` while it works in the background. */
  const [runForm, setRunForm] = useState<{
    key: number;
    server: ServerProfile;
    image: string;
    hidden: boolean;
  } | null>(null);
  const running = useIsMutating({ mutationKey: [RUN_KEY] }) > 0;
  const [paletteOpen, setPaletteOpen] = useState(false);
  /** Servers with terminals (SSH or container shells), in opening order, and whether the panel is shown.
   *  Hidden terminals (other server selected, or toggled off) keep their shells. */
  const [terminals, setTerminals] = useState<ServerTerminals[]>([]);
  const tabSeqRef = useRef(0);
  const newTabKey = () => `tab-${++tabSeqRef.current}`;

  const toggleTerminal = useCallback((id: ServerId) => {
    setTerminals((all) => {
      const existing = all.find((x) => x.id === id);
      if (existing) {
        return all.map((x) => (x.id === id ? { ...x, shown: !x.shown } : x));
      }
      const key = newTabKey();
      return [...all, { id, shown: true, tabs: [{ key, num: 1 }], activeTabKey: key, nextNum: 2 }];
    });
  }, []);

  const addTerminalTab = useCallback((id: ServerId, exec?: TerminalTabItem["exec"]) => {
    setTerminals((all) => {
      const existing = all.find((x) => x.id === id);
      if (!existing) {
        const key = newTabKey();
        return [
          ...all,
          { id, shown: true, tabs: [{ key, num: 1, exec }], activeTabKey: key, nextNum: exec ? 1 : 2 },
        ];
      }
      if (existing.tabs.length >= MAX_TERMINALS_PER_SERVER) {
        return all.map((x) => (x.id === id ? { ...x, shown: true } : x));
      }
      const key = newTabKey();
      return all.map((x) =>
        x.id === id
          ? {
              ...x,
              shown: true,
              tabs: [...x.tabs, { key, num: x.nextNum, exec }],
              activeTabKey: key,
              nextNum: exec ? x.nextNum : x.nextNum + 1,
            }
          : x,
      );
    });
  }, []);

  const selectTerminalTab = useCallback((id: ServerId, tabKey: string) => {
    setTerminals((all) => all.map((x) => (x.id === id ? { ...x, activeTabKey: tabKey } : x)));
  }, []);

  const closeTerminalTab = useCallback((id: ServerId, tabKey: string) => {
    setTerminals((all) =>
      all.flatMap((x) => {
        if (x.id !== id) return [x];
        const idx = x.tabs.findIndex((t) => t.key === tabKey);
        if (idx === -1) return [x];
        const tabs = x.tabs.filter((t) => t.key !== tabKey);
        if (tabs.length === 0) return [];
        const activeTabKey =
          x.activeTabKey === tabKey
            ? tabs[Math.min(idx, tabs.length - 1)].key
            : x.activeTabKey;
        return [{ ...x, tabs, activeTabKey }];
      }),
    );
  }, []);

  const hideTerminal = useCallback((id: ServerId) => {
    setTerminals((all) => all.map((x) => (x.id === id ? { ...x, shown: false } : x)));
  }, []);

  const closeTerminal = useCallback((id: ServerId) => {
    setTerminals((all) => all.filter((x) => x.id !== id));
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      // Ctrl+K belongs to the shell (kill line) inside a terminal.
      const inTerminal = e.target instanceof Element && e.target.closest(".xterm") != null;
      if (inTerminal && !e.metaKey) return;
      if ((e.metaKey || e.ctrlKey) && !e.altKey && e.key.toLowerCase() === "k") {
        if (document.querySelector("dialog[open]:not(.cmdk-dialog)")) return;
        e.preventDefault();
        setPaletteOpen((open) => !open);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const servers = useQuery({
    queryKey: ["servers"],
    queryFn: api.listServers,
    // Local read; tells when a connection drops, is retried or comes back.
    refetchInterval: 3_000,
  });
  const serverId =
    (selected && servers.data?.some((s) => s.profile.id === selected) ? selected : null) ??
    servers.data?.[0]?.profile.id ??
    null;

  const overview = useQuery({
    queryKey: ["overview", serverId],
    queryFn: () => api.serverOverview(serverId!),
    enabled: serverId != null,
    // Re-check a connected server now and then: a host that went away without
    // closing the SSH session is noticed here first, and reconnected.
    refetchInterval: (q) => (q.state.data?.connection.state === "connected" ? 30_000 : false),
  });
  const connected = overview.data?.connection.state === "connected";

  const groups = useQuery({
    queryKey: ["containers", serverId],
    queryFn: () => api.listContainerGroups(serverId!),
    enabled: serverId != null && connected,
    // Until the Docker events stream lands, poll while the tab is open.
    refetchInterval: 15_000,
  });

  // Same query as the Volumes screen; here for the tab's count.
  const volumes = useQuery({
    queryKey: ["volumes", serverId],
    queryFn: () => api.listVolumes(serverId!),
    enabled: serverId != null && connected,
    refetchInterval: 60_000,
  });
  const networks = useQuery({
    queryKey: ["networks", serverId],
    queryFn: () => api.listNetworks(serverId!),
    enabled: serverId != null && connected,
    refetchInterval: 60_000,
  });

  // Projects seen this session, by server: a stack stays listed after
  // `docker compose down` removed its containers, so it can be started again.
  const [knownStacks, setKnownStacks] = useState<Record<string, Record<string, ComposeProject>>>({});
  useEffect(() => {
    if (!serverId || !groups.data) return;
    const seen = groups.data.map(projectOf).filter((p): p is ComposeProject => p != null);
    if (seen.length === 0) return;
    setKnownStacks((all) => {
      const mine = { ...all[serverId] };
      let changed = false;
      for (const p of seen) {
        if (JSON.stringify(mine[p.name]) !== JSON.stringify(p)) {
          mine[p.name] = p;
          changed = true;
        }
      }
      return changed ? { ...all, [serverId]: mine } : all;
    });
  }, [serverId, groups.data]);
  const stackList = useMemo<Stack[]>(() => {
    const byName = new Map<string, Stack>();
    for (const g of groups.data ?? []) {
      if (g.project) byName.set(g.project, { name: g.project, project: projectOf(g), containers: g.containers });
    }
    for (const [name, project] of Object.entries((serverId && knownStacks[serverId]) || {})) {
      if (!byName.has(name)) byName.set(name, { name, project, containers: [] });
    }
    return [...byName.values()].sort((a, b) => a.name.localeCompare(b.name));
  }, [groups.data, serverId, knownStacks]);

  // The server list is polled; when it says the connection changed (dropped,
  // next attempt, back again), reload what is on screen.
  const listedConn = servers.data?.find((s) => s.profile.id === serverId)?.connection;
  const connKey = listedConn && connectionKey(listedConn);
  useEffect(() => {
    if (!connKey || !serverId) return;
    const shown = queryClient.getQueryData<ServerOverview>(["overview", serverId]);
    if (!shown || connectionKey(shown.connection) === connKey) return;
    void queryClient.invalidateQueries({ predicate: (q) => q.queryKey[0] !== "servers" });
  }, [connKey, serverId, queryClient]);

  const refreshAll = () => queryClient.invalidateQueries();
  const connect = useMutation({
    mutationFn: (id: ServerId) => api.connectServer(id),
    onMutate: (id) => closeTerminal(id),
    onSettled: refreshAll,
  });
  const disconnect = useMutation({
    mutationFn: (id: ServerId) => api.disconnectServer(id),
    onMutate: (id) => {
      closeTerminal(id);
      // A failed "Retry" from before must not show on the offline screen.
      connect.reset();
      trustAndConnect.reset();
    },
    onSettled: refreshAll,
  });
  const trustAndConnect = useMutation({
    mutationFn: async ({ id, fingerprint }: { id: ServerId; fingerprint: string }) => {
      await api.trustHostKey(id, fingerprint);
      return api.connectServer(id);
    },
    onMutate: ({ id }) => closeTerminal(id),
    onSettled: refreshAll,
  });

  const selectServer = (id: ServerId) => {
    setSelected(id);
    setForwardsShown(false);
    setOpenContainer(null);
    setOpenImage(null);
    setOpenVolume(null);
    setOpenNetwork(null);
    setOpenStack(null);
    connect.reset();
    trustAndConnect.reset();
  };

  const onSaved = (profile: ServerProfile) => {
    setDialog(null);
    selectServer(profile.id);
    connect.mutate(profile.id);
    void refreshAll();
  };

  const onDeleted = (id: ServerId) => {
    setDialog(null);
    closeTerminal(id);
    if (selected === id) setSelected(null);
    void refreshAll();
  };

  const serverList = servers.data ?? EMPTY_SERVERS;
  const currentTerminal = serverId ? terminals.find((x) => x.id === serverId) : undefined;

  // Close a server's terminal panels when it disconnects or loses connection.
  useEffect(() => {
    const offline = new Set(
      serverList
        .filter((s) => s.connection.state === "disconnected" || s.connection.state === "failed")
        .map((s) => s.profile.id),
    );
    if (offline.size === 0) return;
    setTerminals((all) => {
      if (all.length === 0) return all;
      const next = all.filter((x) => !offline.has(x.id));
      return next.length === all.length ? all : next;
    });
  }, [serverList]);

  // Global terminal toggle shortcut: Ctrl+` on all platforms (avoids macOS Cmd+` window cycling).
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.ctrlKey && !e.metaKey && !e.altKey && (e.key === "`" || e.code === "Backquote")) {
        if (!serverId || !connected || forwardsShown) return;
        if (document.querySelector("dialog[open]")) return;
        e.preventDefault();
        toggleTerminal(serverId);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [serverId, connected, forwardsShown, toggleTerminal]);
  const terminalsFull = (currentTerminal?.tabs.length ?? 0) >= MAX_TERMINALS_PER_SERVER;
  const openExec = (c: { id: string; name: string }, options?: ExecOptions) => {
    if (!serverId) return;
    setForwardsShown(false);
    addTerminalTab(serverId, { ...options, container: c.id, name: c.name });
  };
  const listed = serverList.find((s) => s.profile.id === serverId);
  const openRun = (image = "") => {
    // One at a time: bring back the one still working.
    if (runForm && running) setRunForm({ ...runForm, hidden: false });
    else if (listed) setRunForm({ key: Date.now(), server: listed.profile, image, hidden: false });
  };
  // While the overview loads or fails, the header still comes from the server
  // list, so Edit stays reachable when the server cannot be reached.
  const header = useMemo(
    () => overview.data ?? (listed ? listedOverview(listed) : undefined),
    [overview.data, listed],
  );
  const info = overview.data?.info;
  const stacks = groups.data ? stackList.length : undefined;
  const counts = info
    ? { containers: info.containersTotal, images: info.images, volumes: volumes.data?.length, networks: networks.data?.length, compose: stacks }
    : {};
  const groupNames = [...new Set((servers.data ?? []).map((s) => s.profile.group))];
  const inDetail =
    connected &&
    overview.data != null &&
    ((tab === "containers" && openContainer != null) ||
      (tab === "images" && openImage != null) ||
      (tab === "volumes" && openVolume != null) ||
      (tab === "networks" && openNetwork != null) ||
      (tab === "compose" && openStack != null && stackList.some((s) => s.name === openStack)));

  return (
    <div className="shell">
      <Sidebar
        servers={serverList}
        selectedId={serverId}
        onSelect={selectServer}
        onAdd={() => setDialog({ mode: "add" })}
        onSearch={() => setPaletteOpen(true)}
        forwardsShown={forwardsShown}
        onForwards={() => setForwardsShown(true)}
      />
      <main className="main">
        {forwardsShown && (
          <ForwardsView servers={serverList} serverId={serverId} onSelectServer={selectServer} />
        )}
        {header && !inDetail && !forwardsShown && (
          <ServerHeader
            overview={header}
            onDisconnect={() => disconnect.mutate(header.profile.id)}
            disconnecting={disconnect.isPending}
            onEdit={() => setDialog({ mode: "edit", profile: header.profile })}
            terminalShown={
              Boolean(
                terminals.some((x) => x.id === header.profile.id && x.shown) &&
                  header.connection.state === "connected",
              )
            }
            terminalCount={terminals.find((x) => x.id === header.profile.id)?.tabs.length ?? 0}
            onToggleTerminal={() => toggleTerminal(header.profile.id)}
            onRun={() => openRun()}
          />
        )}
        {overview.data && connected && !inDetail && !forwardsShown && (
          <ResourceTabs active={tab} onChange={setTab} counts={counts} />
        )}
        {runForm && (
          <RunContainer
            key={runForm.key}
            serverId={runForm.server.id}
            serverName={runForm.server.name}
            production={runForm.server.production}
            initialImage={runForm.image}
            hidden={runForm.hidden}
            onHide={() => setRunForm((f) => f && { ...f, hidden: true })}
            onShow={() => setRunForm((f) => f && { ...f, hidden: false })}
            onClose={() => setRunForm(null)}
            onOpenContainer={(c) => {
              if (serverId !== runForm.server.id) selectServer(runForm.server.id);
              showContainer(c.id);
            }}
          />
        )}
        <div className="main-scroll" hidden={forwardsShown}>
          {servers.isLoading || overview.isLoading ? (
            <p className="empty">{t("loading")}</p>
          ) : servers.error || overview.error ? (
            <ErrorBox
              error={(servers.error ?? overview.error) as unknown}
              onRetry={() => void (servers.error ? servers.refetch() : overview.refetch())}
            />
          ) : servers.data?.length === 0 ? (
            <div className="empty">
              <h2>{t("sidebar.empty")}</h2>
              <p>
                <button
                  className="btn btn-primary"
                  type="button"
                  onClick={() => setDialog({ mode: "add" })}
                >
                  {t("sidebar.addServer")}
                </button>
              </p>
            </div>
          ) : overview.data && !connected ? (
            <OfflinePanel
              overview={overview.data}
              connecting={connect.isPending || trustAndConnect.isPending}
              error={(trustAndConnect.error ?? connect.error) as unknown}
              onConnect={() => connect.mutate(overview.data.profile.id)}
              onTrust={(fingerprint) =>
                trustAndConnect.mutate({ id: overview.data.profile.id, fingerprint })
              }
              onStop={() => disconnect.mutate(overview.data.profile.id)}
              onEdit={() => setDialog({ mode: "edit", profile: overview.data.profile })}
            />
          ) : tab === "overview" && overview.data ? (
            <OverviewView overview={overview.data} groups={groups.data} onOpen={setTab} onOpenStack={showStack} />
          ) : tab === "images" && overview.data ? (
            openImage ? (
              <ImageDetailView
                key={openImage}
                serverId={overview.data.profile.id}
                serverName={overview.data.profile.name}
                production={overview.data.profile.production}
                imageId={openImage}
                onRun={openRun}
                containers={groups.data?.flatMap((g) => g.containers)}
                onOpenOverview={() => setTab("overview")}
                onBack={() => setOpenImage(null)}
                onOpenContainer={showContainer}
              />
            ) : (
              <ImagesView
                key={overview.data.profile.id}
                serverId={overview.data.profile.id}
                production={overview.data.profile.production}
                containers={groups.data?.flatMap((g) => g.containers)}
                onOpen={setOpenImage}
                onRun={openRun}
              />
            )
          ) : tab === "volumes" && overview.data ? (
            openVolume ? (
              <VolumeDetailView
                key={openVolume}
                serverId={overview.data.profile.id}
                serverName={overview.data.profile.name}
                production={overview.data.profile.production}
                name={openVolume}
                containers={groups.data?.flatMap((g) => g.containers)}
                onOpenOverview={() => setTab("overview")}
                onBack={() => setOpenVolume(null)}
                onOpenContainer={showContainer}
              />
            ) : (
              <VolumesView
                key={overview.data.profile.id}
                serverId={overview.data.profile.id}
                production={overview.data.profile.production}
                containers={groups.data?.flatMap((g) => g.containers)}
                onOpen={setOpenVolume}
              />
            )
          ) : tab === "networks" && overview.data ? (
            openNetwork ? (
              <NetworkDetailView
                key={openNetwork}
                serverId={overview.data.profile.id}
                serverName={overview.data.profile.name}
                production={overview.data.profile.production}
                network={openNetwork}
                containers={groups.data?.flatMap((g) => g.containers)}
                onOpenOverview={() => setTab("overview")}
                onBack={() => setOpenNetwork(null)}
                onOpenContainer={showContainer}
              />
            ) : (
              <NetworksView
                key={overview.data.profile.id}
                serverId={overview.data.profile.id}
                production={overview.data.profile.production}
                containers={groups.data?.flatMap((g) => g.containers)}
                onOpen={setOpenNetwork}
              />
            )
          ) : tab === "compose" && overview.data ? (
            groups.error ? (
              <ErrorBox error={groups.error as unknown} onRetry={() => void groups.refetch()} />
            ) : !groups.data ? (
              <p className="empty">{t("loading")}</p>
            ) : openStack && stackList.some((s) => s.name === openStack) ? (
              <ComposeDetailView
                key={openStack}
                serverId={overview.data.profile.id}
                serverName={overview.data.profile.name}
                production={overview.data.profile.production}
                stack={stackList.find((s) => s.name === openStack)!}
                onOpenOverview={() => setTab("overview")}
                onBack={() => setOpenStack(null)}
                onOpenContainer={showContainer}
              />
            ) : (
              <ComposeView
                key={overview.data.profile.id}
                serverId={overview.data.profile.id}
                production={overview.data.profile.production}
                stacks={stackList}
                onOpen={setOpenStack}
              />
            )
          ) : tab === "events" && overview.data ? (
            <EventsView
              key={overview.data.profile.id}
              serverId={overview.data.profile.id}
              serverName={overview.data.profile.name}
              production={overview.data.profile.production}
              containers={groups.data?.flatMap((g) => g.containers)}
              volumes={volumes.data}
              networks={networks.data}
              onOpenContainer={showContainer}
              onOpenImage={showImage}
              onOpenVolume={showVolume}
              onOpenNetwork={showNetwork}
            />
          ) : tab !== "containers" ? (
            <div className="empty">
              <h2>{t("comingSoon.title")}</h2>
              <p>{t("comingSoon.body", { screen: t(`tabs.${tab}`) })}</p>
            </div>
          ) : groups.error ? (
            <ErrorBox error={groups.error as unknown} onRetry={() => void groups.refetch()} />
          ) : openContainer && overview.data ? (
            <ContainerDetailView
              key={openContainer}
              serverId={overview.data.profile.id}
              serverName={overview.data.profile.name}
              production={overview.data.profile.production}
              containerId={openContainer}
              terminalsFull={terminalsFull}
              onExec={openExec}
              onExecWith={setExecDialog}
              onOpenOverview={() => setTab("overview")}
              onBack={() => setOpenContainer(null)}
              onOpenStack={showStack}
              onOpenVolume={showVolume}
              onOpenNetwork={showNetwork}
            />
          ) : groups.data && overview.data ? (
            <ContainersView
              onOpenStack={showStack}
              serverId={overview.data.profile.id}
              production={overview.data.profile.production}
              groups={groups.data}
              terminalsFull={terminalsFull}
              onExec={openExec}
              onExecWith={setExecDialog}
              onOpen={setOpenContainer}
            />
          ) : (
            <p className="empty">{t("loading")}</p>
          )}
        </div>
        <TransferBar />
        <Suspense fallback={null}>
          {terminals.map((entry) => {
            const item = serverList.find((s) => s.profile.id === entry.id);
            const p = item?.profile;
            if (!p) return null;
            const isConnected =
              entry.id === serverId ? connected : item.connection.state === "connected";
            return (
              <TerminalPanel
                key={entry.id}
                serverId={entry.id}
                address={`${p.user}@${p.host}:${p.port}`}
                production={p.production}
                connected={isConnected}
                active={entry.shown && entry.id === serverId && isConnected && !forwardsShown}
                tabs={entry.tabs}
                activeTabKey={entry.activeTabKey}
                onSelectTab={(tabKey) => selectTerminalTab(entry.id, tabKey)}
                onNewTab={() => addTerminalTab(entry.id)}
                onCloseTab={(tabKey) => closeTerminalTab(entry.id, tabKey)}
                onHide={() => hideTerminal(entry.id)}
                onCloseAll={() => closeTerminal(entry.id)}
              />
            );
          })}
        </Suspense>
      </main>
      {paletteOpen && (
        <CommandPalette
          servers={serverList}
          currentServer={header}
          connected={connected}
          groups={groups.data}
          stacks={stackList}
          volumes={volumes.data}
          networks={networks.data}
          terminalShown={Boolean(currentTerminal?.shown && connected && !forwardsShown)}
          terminalCount={currentTerminal?.tabs.length ?? 0}
          onClose={() => setPaletteOpen(false)}
          onSelectServer={selectServer}
          onOpenTab={setTab}
          onOpenContainer={showContainer}
          onOpenImage={showImage}
          onOpenVolume={showVolume}
          onOpenNetwork={showNetwork}
          onOpenStack={showStack}
          onAddServer={() => setDialog({ mode: "add" })}
          onEditServer={(profile) => setDialog({ mode: "edit", profile })}
          onConnect={(id) => connect.mutate(id)}
          onDisconnect={(id) => disconnect.mutate(id)}
          onToggleTerminal={() => {
            if (!serverId) return;
            // From the Port forwarding page, one that is open only needs showing.
            if (!(forwardsShown && currentTerminal?.shown)) toggleTerminal(serverId);
            setForwardsShown(false);
          }}
          onExec={openExec}
          onRun={() => openRun()}
          onNewTerminalTab={() => {
            if (!serverId) return;
            setForwardsShown(false);
            addTerminalTab(serverId);
          }}
          onForwards={() => setForwardsShown(true)}
        />
      )}
      {execDialog && (
        <ExecDialog
          name={execDialog.name}
          onCancel={() => setExecDialog(null)}
          onOpen={(options) => {
            openExec(execDialog, options);
            setExecDialog(null);
          }}
        />
      )}
      {dialog && (
        <ServerDialog
          key={dialog.mode === "edit" ? dialog.profile.id : "new"}
          editing={dialog.mode === "edit" ? dialog.profile : undefined}
          groups={groupNames}
          onClose={() => setDialog(null)}
          onSaved={onSaved}
          onDeleted={onDeleted}
        />
      )}
    </div>
  );
}

function OfflinePanel({
  overview,
  connecting,
  error,
  onConnect,
  onTrust,
  onStop,
  onEdit,
}: {
  overview: ServerOverview;
  connecting: boolean;
  error: unknown;
  onConnect: () => void;
  onTrust: (fingerprint: string) => void;
  /** Stops the automatic attempts to reconnect. */
  onStop: () => void;
  onEdit: () => void;
}) {
  const { t } = useTranslation();
  const conn = overview.connection;
  const e = error as Partial<CommandError> | null;
  // A failed "Retry" does not end the automatic attempts.
  const failed =
    !connecting && conn.state !== "reconnecting" && (error != null || conn.state === "failed");
  const detail = e?.message ?? (conn.state === "failed" ? conn.message : undefined);

  // A saved server whose host key was never confirmed: show it and ask.
  if (!connecting && e?.code === "hostKeyUnknown" && e.hostKey) {
    const fingerprint = e.hostKey;
    return (
      <div className="empty">
        <h2>{t("server.keyUnknownTitle")}</h2>
        <p>{t("server.keyUnknownBody")}</p>
        <p>
          <code className="mono fingerprint">{fingerprint}</code>
        </p>
        <p>
          <button className="btn btn-primary" type="button" onClick={() => onTrust(fingerprint)}>
            {t("server.trustAndConnect")}
          </button>
        </p>
      </div>
    );
  }

  const reconnecting = !failed && (conn.state === "reconnecting" || conn.state === "connecting");

  return (
    <div className="empty">
      <h2>
        {reconnecting && (
          <>
            <span className="spinner" aria-hidden="true" />{" "}
          </>
        )}
        {failed
          ? t("server.failedTitle")
          : conn.state === "reconnecting"
            ? t("server.reconnectingTitle", { name: overview.profile.name })
            : conn.state === "connecting"
              ? t("server.connectingTitle", { name: overview.profile.name })
              : t("server.offlineTitle")}
      </h2>
      {failed ? (
        <>
          {error != null && <p role="alert">{errorText(t, error)}</p>}
          {detail && <p className="mono faint">{detail}</p>}
        </>
      ) : conn.state === "reconnecting" ? (
        <>
          <p>{t("server.reconnectingBody", { name: overview.profile.name })}</p>
          <p className="faint">{t("server.reconnectingAttempt", { attempt: conn.attempt })}</p>
        </>
      ) : conn.state === "connecting" ? null : (
        <p>{t("server.offlineBody", { name: overview.profile.name })}</p>
      )}
      <p className="empty-actions">
        {!overview.builtin && (
          <button className="btn" type="button" onClick={onEdit}>
            {t("server.editServer")}
          </button>
        )}
        {conn.state === "reconnecting" && (
          <button className="btn" type="button" onClick={onStop} disabled={connecting}>
            {t("server.stopReconnecting")}
          </button>
        )}
        <button
          className="btn btn-primary"
          type="button"
          onClick={onConnect}
          disabled={connecting || conn.state === "connecting"}
        >
          {connecting || conn.state === "connecting"
            ? t("server.connecting")
            : failed || conn.state === "reconnecting"
              ? t("server.retry")
              : t("server.connect")}
        </button>
      </p>
    </div>
  );
}

/** Changes whenever the offline screen or the data on screen must. */
function connectionKey(c: ConnectionState): string {
  return c.state === "reconnecting" ? `${c.state} ${c.attempt}` : c.state;
}

function listedOverview(item: ServerListItem): ServerOverview {
  const { profile } = item;
  return {
    profile,
    address: `${profile.user}@${profile.host}:${profile.port}`,
    connection: item.connection,
    info: null,
    builtin: item.builtin,
    hostKeyVerified: null,
  };
}

type T = ReturnType<typeof useTranslation>["t"];

function errorText(t: T, error: unknown): string {
  const e = error as Partial<CommandError> & { message?: string };
  const key = `errors.${e.code}`;
  return e.code && t(key) !== key
    ? t(key)
    : t("errors.generic", { message: e.message ?? String(error) });
}

function ErrorBox({ error, onRetry }: { error: unknown; onRetry?: () => void }) {
  const { t } = useTranslation();
  const e = error as Partial<CommandError>;
  return (
    <div className="empty" role="alert">
      <p title={e.message}>{errorText(t, error)}</p>
      {onRetry && (
        <p>
          <button className="btn" type="button" onClick={onRetry}>
            {t("errors.retry")}
          </button>
        </p>
      )}
    </div>
  );
}

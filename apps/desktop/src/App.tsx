import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "./api/client";
import type { CommandError, ServerId } from "./api/types";
import { ContainersView } from "./components/ContainersView";
import { ResourceTabs, type Tab } from "./components/ResourceTabs";
import { ServerHeader } from "./components/ServerHeader";
import { Sidebar } from "./components/Sidebar";

export function App() {
  const { t } = useTranslation();
  const [selected, setSelected] = useState<ServerId | null>(null);
  const [tab, setTab] = useState<Tab>("containers");

  const servers = useQuery({ queryKey: ["servers"], queryFn: api.listServers });
  const serverId = selected ?? servers.data?.[0]?.profile.id ?? null;

  const overview = useQuery({
    queryKey: ["overview", serverId],
    queryFn: () => api.serverOverview(serverId!),
    enabled: serverId != null,
  });
  const connected = overview.data?.connection.state === "connected";

  const groups = useQuery({
    queryKey: ["containers", serverId],
    queryFn: () => api.listContainerGroups(serverId!),
    enabled: serverId != null && connected,
  });

  const info = overview.data?.info;
  const counts = info ? { containers: info.containersTotal, images: info.images } : {};

  return (
    <div className="shell">
      <Sidebar servers={servers.data ?? []} selectedId={serverId} onSelect={setSelected} />
      <main className="main">
        {overview.data && <ServerHeader overview={overview.data} />}
        {overview.data && connected && (
          <ResourceTabs active={tab} onChange={setTab} counts={counts} />
        )}
        <div className="main-scroll">
          {servers.isLoading || overview.isLoading ? (
            <p className="empty">{t("loading")}</p>
          ) : servers.error || overview.error ? (
            <ErrorBox error={(servers.error ?? overview.error) as unknown} />
          ) : overview.data && !connected ? (
            <div className="empty">
              <h2>{t("server.offlineTitle")}</h2>
              <p>{t("server.offlineBody", { name: overview.data.profile.name })}</p>
              <p>
                <button className="btn btn-primary" type="button">
                  {t("server.connect")}
                </button>
              </p>
            </div>
          ) : tab !== "containers" ? (
            <div className="empty">
              <h2>{t("comingSoon.title")}</h2>
              <p>{t("comingSoon.body", { screen: t(`tabs.${tab}`) })}</p>
            </div>
          ) : groups.error ? (
            <ErrorBox error={groups.error as unknown} onRetry={() => void groups.refetch()} />
          ) : groups.data ? (
            <ContainersView groups={groups.data} />
          ) : (
            <p className="empty">{t("loading")}</p>
          )}
        </div>
      </main>
    </div>
  );
}

function ErrorBox({ error, onRetry }: { error: unknown; onRetry?: () => void }) {
  const { t, i18n } = useTranslation();
  const e = error as Partial<CommandError> & { message?: string };
  const key = `errors.${e.code}`;
  const text = e.code && i18n.exists(key) ? t(key) : t("errors.generic", { message: e.message ?? String(error) });
  return (
    <div className="empty" role="alert">
      <p title={e.message}>{text}</p>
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

import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, ContainerSummary, ServerId, VolumeDetail } from "../api/types";
import { formatBytes, formatRelative } from "../lib/format";
import { shortVolumeName, type VolumeUser } from "../lib/volumes";
import { ContainerStateBadge } from "./Status";
import { useVolumeActions } from "./VolumeActions";

interface Props {
  serverId: ServerId;
  serverName: string;
  production: boolean;
  name: string;
  containers: ContainerSummary[] | undefined;
  onOpenOverview: () => void;
  onBack: () => void;
  onOpenContainer: (id: string) => void;
}

export function VolumeDetailView({
  serverId,
  serverName,
  production,
  name,
  containers,
  onOpenOverview,
  onBack,
  onOpenContainer,
}: Props) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";

  const detail = useQuery({
    queryKey: ["volume", serverId, name],
    queryFn: () => api.inspectVolume(serverId, name),
    retry: (n, e) => (e as unknown as CommandError).code !== "dockerNotFound" && n < 2,
  });
  // Shared with the list: the same slow /system/df answer.
  const usage = useQuery({
    queryKey: ["volumeUsage", serverId],
    queryFn: () => api.volumeUsage(serverId),
    staleTime: 5 * 60_000,
  });
  const actions = useVolumeActions({
    serverId,
    production,
    volumes: undefined,
    usage: usage.data,
    containers,
    onRemoved: (failed) => {
      if (failed === 0) onBack();
    },
  });
  const d = detail.data;

  const err = detail.error as unknown as CommandError | null;
  if (err && !d) {
    const gone = err.code === "dockerNotFound";
    return (
      <div className="empty" role="alert">
        <h2>{gone ? t("volumeDetail.goneTitle") : t("detail.errorTitle")}</h2>
        <p className="mono faint">{err.message}</p>
        <p className="empty-actions">
          <button type="button" className="btn" onClick={onBack}>
            {t("volumeDetail.back")}
          </button>
          {!gone && (
            <button type="button" className="btn btn-primary" onClick={() => void detail.refetch()}>
              {t("errors.retry")}
            </button>
          )}
        </p>
      </div>
    );
  }
  if (!d) return <p className="empty">{t("loading")}</p>;

  const title = shortVolumeName(d.name);
  const users = actions.users.get(d.name)?.all ?? [];
  const size = actions.sizes.get(d.name)?.size;
  const busy = actions.removing || actions.busy.size > 0;
  const sub = [
    d.driver,
    size != null ? formatBytes(size, lang) : usage.isFetching ? t("volumes.measuring") : null,
    d.created ? t("volumeDetail.createdAgo", { ago: formatRelative(d.created, lang) }) : null,
  ].filter(Boolean);

  return (
    <div className="detail">
      <nav className="crumbs" aria-label={t("detail.breadcrumb")}>
        <button type="button" className="link" onClick={onOpenOverview}>
          {serverName}
        </button>
        {production && <span className="tag-prod">{t("server.production")}</span>}
        <span aria-hidden="true">/</span>
        <button type="button" className="link" onClick={onBack}>
          {t("tabs.volumes")}
        </button>
        <span aria-hidden="true">/</span>
        <span aria-current="page">{title}</span>
      </nav>

      <header className="server-header detail-head">
        <div className="title">
          <div className="title-row">
            <h1 className="mono" title={d.name}>
              {title}
            </h1>
            {d.anonymous && <span className="pill pill-off">{t("volumes.anonymousBadge")}</span>}
            {d.composeProject && <span className="pill pill-off">{d.composeProject}</span>}
          </div>
          <div className="sub mono">{sub.join(" · ")}</div>
        </div>
        <div className="actions">
          <button
            type="button"
            className="btn btn-outline-danger"
            disabled={busy}
            onClick={() => actions.requestRemove([d.name])}
          >
            {busy ? t("actions.working") : t("volumeDetail.remove")}
          </button>
        </div>
      </header>
      <div className="banners">{actions.banners}</div>

      <div className="detail-body">
        <InfoTab detail={d} size={size} users={users} onOpenContainer={onOpenContainer} />
      </div>
      {actions.dialogs}
    </div>
  );
}

function InfoTab({
  detail: d,
  size,
  users,
  onOpenContainer,
}: {
  detail: VolumeDetail;
  size: number | null | undefined;
  users: VolumeUser[];
  onOpenContainer: (id: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const rows: [string, string][] = [
    [t("volumeDetail.fields.name"), d.name],
    [t("volumeDetail.fields.driver"), d.driver],
    [t("volumeDetail.fields.scope"), d.scope || "—"],
    [t("volumeDetail.fields.mountpoint"), d.mountpoint || "—"],
    [
      t("volumeDetail.fields.created"),
      d.created ? `${new Date(d.created * 1000).toLocaleString(lang)} (${formatRelative(d.created, lang)})` : "—",
    ],
    [t("volumeDetail.fields.size"), size != null ? formatBytes(size, lang) : "—"],
  ];
  if (d.composeProject) rows.push([t("volumeDetail.fields.compose"), d.composeProject]);
  const labels = Object.entries(d.labels);
  const options = Object.entries(d.options);

  return (
    <div className="mounts">
      <section className="ov-section">
        <h2>{t("volumeDetail.usedBy", { count: users.length })}</h2>
        {users.length === 0 ? (
          <p className="faint small">{t("volumeDetail.noneUsing")}</p>
        ) : (
          <div className="table-wrap">
            <table className="t">
              <thead>
                <tr>
                  <th scope="col">{t("containers.cols.name")}</th>
                  <th scope="col" style={{ width: "22%" }}>{t("containers.cols.status")}</th>
                  <th scope="col" style={{ width: "40%" }}>{t("volumeDetail.mountedAt")}</th>
                </tr>
              </thead>
              <tbody>
                {users.map(({ container: c, mount: m }) => (
                  <tr key={`${c.id}-${m.destination}`}>
                    <th scope="row">
                      <button type="button" className="row-link" onClick={() => onOpenContainer(c.id)}>
                        {c.name}
                      </button>
                    </th>
                    <td>
                      <ContainerStateBadge state={c.state} exitCode={c.exitCode} />
                    </td>
                    <td className="mono wrap-any">
                      {m.destination}
                      {m.readOnly && <span className="faint"> · {t("volumeDetail.readOnly")}</span>}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {users.length > 0 && <p className="faint small">{t("volumeDetail.inUseNote")}</p>}
      </section>

      <section className="ov-section">
        <h2>{t("volumeDetail.info")}</h2>
        <dl className="kv">
          {rows.map(([k, v]) => (
            <div key={k}>
              <dt>{k}</dt>
              <dd className="mono wrap-any">{v}</dd>
            </div>
          ))}
        </dl>
      </section>

      {options.length > 0 && (
        <section className="ov-section">
          <h2>{t("volumeDetail.options")}</h2>
          <dl className="kv">
            {options.map(([k, v]) => (
              <div key={k}>
                <dt className="mono">{k}</dt>
                <dd className="mono wrap-any">{v || "—"}</dd>
              </div>
            ))}
          </dl>
        </section>
      )}

      {labels.length > 0 && (
        <section className="ov-section">
          <h2>{t("detail.labels")}</h2>
          <dl className="kv">
            {labels.map(([k, v]) => (
              <div key={k}>
                <dt className="mono">{k}</dt>
                <dd className="mono wrap-any">{v || "—"}</dd>
              </div>
            ))}
          </dl>
        </section>
      )}

      <details className="raw">
        <summary>{t("detail.rawJson")}</summary>
        <pre className="mono">{d.raw}</pre>
      </details>
    </div>
  );
}

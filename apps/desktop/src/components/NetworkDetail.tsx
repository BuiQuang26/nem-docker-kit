import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, ContainerSummary, NetworkDetail, ServerId } from "../api/types";
import { formatRelative } from "../lib/format";
import { ACTIVE_STATES, type NetworkUser, subnetsOf } from "../lib/networks";
import { useNetworkActions } from "./NetworkActions";
import { ContainerStateBadge } from "./Status";

interface Props {
  serverId: ServerId;
  serverName: string;
  production: boolean;
  /** Id or name. */
  network: string;
  containers: ContainerSummary[] | undefined;
  onOpenOverview: () => void;
  onBack: () => void;
  onOpenContainer: (id: string) => void;
}

export function NetworkDetailView({
  serverId,
  serverName,
  production,
  network,
  containers,
  onOpenOverview,
  onBack,
  onOpenContainer,
}: Props) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";

  const detail = useQuery({
    queryKey: ["network", serverId, network],
    queryFn: () => api.inspectNetwork(serverId, network),
    retry: (n, e) => (e as unknown as CommandError).code !== "dockerNotFound" && n < 2,
    refetchInterval: 30_000,
  });
  const d = detail.data;
  const actions = useNetworkActions({
    serverId,
    production,
    networks: d ? [d] : undefined,
    containers,
    onRemoved: (failed) => {
      if (failed === 0) onBack();
    },
  });

  const err = detail.error as unknown as CommandError | null;
  if (err && !d) {
    const gone = err.code === "dockerNotFound";
    return (
      <div className="empty" role="alert">
        <h2>{gone ? t("networkDetail.goneTitle") : t("detail.errorTitle")}</h2>
        <p className="mono faint">{err.message}</p>
        <p className="empty-actions">
          <button type="button" className="btn" onClick={onBack}>
            {t("networkDetail.back")}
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

  const users = actions.users.get(d.id)?.all ?? [];
  const noNet = d.driver === "host" || d.driver === "null";
  const busy = actions.removing;
  const sub = [
    d.driver,
    d.scope,
    subnetsOf(d).join(", ") || null,
    d.created ? t("networkDetail.createdAgo", { ago: formatRelative(d.created, lang) }) : null,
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
          {t("tabs.networks")}
        </button>
        <span aria-hidden="true">/</span>
        <span aria-current="page">{d.name}</span>
      </nav>

      <header className="server-header detail-head">
        <div className="title">
          <div className="title-row">
            <h1 className="mono" title={d.id}>
              {d.name}
            </h1>
            {d.builtin && <span className="pill pill-off">{t("networks.builtinBadge")}</span>}
            {d.internal && (
              <span className="pill pill-off" title={t("networks.internalHelp")}>
                {t("networks.internalBadge")}
              </span>
            )}
            {d.composeProject && <span className="pill pill-off">{d.composeProject}</span>}
          </div>
          <div className="sub mono">{sub.join(" · ")}</div>
        </div>
        <div className="actions">
          {!noNet && (
            <button type="button" className="btn" onClick={() => actions.openConnect(d)}>
              {t("networkDetail.connect")}
            </button>
          )}
          {!d.builtin && (
            <button
              type="button"
              className="btn btn-outline-danger"
              disabled={busy}
              onClick={() => actions.requestRemove([d.id])}
            >
              {busy ? t("actions.working") : t("networkDetail.remove")}
            </button>
          )}
        </div>
      </header>
      <div className="banners">{actions.banners}</div>

      <div className="detail-body">
        <InfoTab
          detail={d}
          users={users}
          busy={actions.busy}
          canDisconnect={!noNet}
          onOpenContainer={onOpenContainer}
          onDisconnect={(c) => actions.requestDisconnect(d, c)}
        />
      </div>
      {actions.dialogs}
    </div>
  );
}

function InfoTab({
  detail: d,
  users,
  busy,
  canDisconnect,
  onOpenContainer,
  onDisconnect,
}: {
  detail: NetworkDetail;
  users: NetworkUser[];
  busy: Set<string>;
  canDisconnect: boolean;
  onOpenContainer: (id: string) => void;
  onDisconnect: (c: ContainerSummary) => void;
}) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const yesNo = (b: boolean) => (b ? t("networkDetail.yes") : t("networkDetail.no"));
  const rows: [string, string][] = [
    [t("networkDetail.fields.name"), d.name],
    [t("networkDetail.fields.id"), d.id],
    [t("networkDetail.fields.driver"), d.driver],
    [t("networkDetail.fields.scope"), d.scope || "—"],
    [
      t("networkDetail.fields.created"),
      d.created ? `${new Date(d.created * 1000).toLocaleString(lang)} (${formatRelative(d.created, lang)})` : "—",
    ],
    [t("networkDetail.fields.internal"), yesNo(d.internal)],
    [t("networkDetail.fields.attachable"), yesNo(d.attachable)],
    [t("networkDetail.fields.ipv6"), yesNo(d.ipv6)],
  ];
  if (d.composeProject) rows.push([t("networkDetail.fields.compose"), d.composeProject]);
  const labels = Object.entries(d.labels);
  const options = Object.entries(d.options);
  const endpoint = (id: string) => d.endpoints.find((e) => e.containerId === id);
  const noNet = d.driver === "host" || d.driver === "null";

  return (
    <div className="mounts">
      <section className="ov-section">
        <h2>{t("networkDetail.containers", { count: users.length })}</h2>
        {users.length === 0 ? (
          <p className="faint small">{t("networkDetail.noneUsing")}</p>
        ) : (
          <div className="table-wrap">
            <table className="t t-fit">
              <thead>
                <tr>
                  <th scope="col">{t("containers.cols.name")}</th>
                  <th scope="col" style={{ width: "18%" }}>{t("containers.cols.status")}</th>
                  <th scope="col" style={{ width: "21%" }}>{t("networkDetail.ipv4")}</th>
                  <th scope="col" style={{ width: "21%" }}>{t("networkDetail.mac")}</th>
                  {canDisconnect && (
                    <th scope="col" style={{ width: "96px" }}>
                      <span className="sr-only">{t("images.cols.actions")}</span>
                    </th>
                  )}
                </tr>
              </thead>
              <tbody>
                {users.map(({ container: c, link }) => {
                  const ep = endpoint(c.id);
                  const running = ACTIVE_STATES.has(c.state);
                  return (
                    <tr key={c.id} className={busy.has(c.id) ? "busy" : undefined}>
                      <th scope="row">
                        <button type="button" className="row-link" onClick={() => onOpenContainer(c.id)}>
                          {c.name}
                        </button>
                      </th>
                      <td>
                        <ContainerStateBadge state={c.state} exitCode={c.exitCode} />
                      </td>
                      <td className="mono">
                        {ep?.ipv4 ?? link.ip ?? <span className="faint">—</span>}
                        {ep?.ipv6 && <div className="faint">{ep.ipv6}</div>}
                      </td>
                      <td className="mono muted">{(running && ep?.mac) || <span className="faint">—</span>}</td>
                      {canDisconnect && (
                        <td>
                          <button
                            type="button"
                            className="btn btn-sm"
                            disabled={busy.has(c.id)}
                            onClick={() => onDisconnect(c)}
                          >
                            {busy.has(c.id) ? t("actions.working") : t("networkDetail.disconnect")}
                          </button>
                        </td>
                      )}
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
        <p className="faint small">
          {d.builtin ? t("networkDetail.builtinNote") : users.length > 0 ? t("networkDetail.inUseNote") : null}
          {noNet && ` ${t("networkDetail.hostNote")}`}
        </p>
      </section>

      <section className="ov-section">
        <h2>{t("networkDetail.ipam")}</h2>
        {d.pools.length === 0 ? (
          <p className="faint small">{t("networkDetail.noPools")}</p>
        ) : (
          d.pools.map((p, i) => (
            <dl className="kv" key={p.subnet ?? i}>
              <div>
                <dt>{t("networkDetail.fields.subnet")}</dt>
                <dd className="mono">{p.subnet ?? "—"}</dd>
              </div>
              <div>
                <dt>{t("networkDetail.fields.gateway")}</dt>
                <dd className="mono">{p.gateway ?? "—"}</dd>
              </div>
              {p.ipRange && (
                <div>
                  <dt>{t("networkDetail.fields.ipRange")}</dt>
                  <dd className="mono">{p.ipRange}</dd>
                </div>
              )}
            </dl>
          ))
        )}
        <p className="faint small">
          {t("networkDetail.fields.ipamDriver")}: <span className="mono">{d.ipamDriver}</span>
        </p>
      </section>

      <section className="ov-section">
        <h2>{t("networkDetail.info")}</h2>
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
          <h2>{t("networkDetail.options")}</h2>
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

import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, ContainerSummary, ImageDetail, ServerId } from "../api/types";
import { formatBytes, formatRelative } from "../lib/format";
import { shortImageId } from "../lib/images";
import { onTabListKeyDown } from "../lib/tablist";
import { EnvTab } from "./ContainerDetail";
import { useImageActions } from "./ImageActions";
import { ContainerStateBadge } from "./Status";

const TABS = ["info", "layers", "env"] as const;
type DetailTab = (typeof TABS)[number];

interface Props {
  serverId: ServerId;
  serverName: string;
  production: boolean;
  imageId: string;
  containers: ContainerSummary[] | undefined;
  onOpenOverview: () => void;
  onBack: () => void;
  onOpenContainer: (id: string) => void;
  /** Opens the Run container form for this image. */
  onRun: (ref: string) => void;
}

export function ImageDetailView({
  serverId,
  serverName,
  production,
  imageId,
  containers,
  onOpenOverview,
  onBack,
  onOpenContainer,
  onRun,
}: Props) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const [tab, setTab] = useState<DetailTab>("info");

  const detail = useQuery({
    queryKey: ["image", serverId, imageId],
    queryFn: () => api.inspectImage(serverId, imageId),
    retry: (n, e) => (e as unknown as CommandError).code !== "dockerNotFound" && n < 2,
  });
  const actions = useImageActions({
    serverId,
    production,
    images: undefined,
    containers,
    // Removing the image (all its tags) from its own page goes back to the list.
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
        <h2>{gone ? t("imageDetail.goneTitle") : t("detail.errorTitle")}</h2>
        <p className="mono faint">{err.message}</p>
        <p className="empty-actions">
          <button type="button" className="btn" onClick={onBack}>
            {t("imageDetail.back")}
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

  const title = d.tags[0] ?? `<none> ${shortImageId(d.id)}`;
  const users = actions.users.get(d.id)?.all ?? [];
  const removeTargets = (d.tags.length ? d.tags : [d.id]).map((ref) => ({
    ref,
    label: d.tags.length ? ref : title,
    imageId: d.id,
  }));
  const busy = actions.removing || actions.busy.size > 0;

  return (
    <div className="detail">
      <nav className="crumbs" aria-label={t("detail.breadcrumb")}>
        <button type="button" className="link" onClick={onOpenOverview}>
          {serverName}
        </button>
        {production && <span className="tag-prod">{t("server.production")}</span>}
        <span aria-hidden="true">/</span>
        <button type="button" className="link" onClick={onBack}>
          {t("tabs.images")}
        </button>
        <span aria-hidden="true">/</span>
        <span aria-current="page">{title}</span>
      </nav>

      <header className="server-header detail-head">
        <div className="title">
          <div className="title-row">
            <h1 className="mono">{title}</h1>
            {d.tags.length === 0 && <span className="pill pill-warn">{t("images.danglingBadge")}</span>}
            {d.tags.length > 1 && (
              <span className="faint small">{t("imageDetail.moreTags", { count: d.tags.length - 1 })}</span>
            )}
          </div>
          <div className="sub mono">
            {[shortImageId(d.id), d.platform, formatBytes(d.size, lang), t("imageDetail.builtAgo", { ago: formatRelative(d.created, lang) })].join(" · ")}
          </div>
        </div>
        <div className="actions">
          <button type="button" className="btn" onClick={() => onRun(d.tags[0] ?? d.id)}>
            {t("server.run")}
          </button>
          {d.tags.length > 0 && (
            <button
              type="button"
              className="btn"
              disabled={actions.pulling}
              onClick={() => actions.repull(d.tags[0])}
            >
              {actions.pulling ? t("images.pullingShort") : t("images.repull")}
            </button>
          )}
          <button
            type="button"
            className="btn btn-outline-danger"
            disabled={busy}
            onClick={() => actions.requestRemove(removeTargets)}
          >
            {busy ? t("actions.working") : t("imageDetail.remove")}
          </button>
        </div>
      </header>
      <div className="banners">{actions.banners}</div>

      <div
        className="tabs"
        role="tablist"
        aria-label={t("detail.tabsLabel")}
        onKeyDown={(e) => onTabListKeyDown(e, TABS, tab, setTab)}
      >
        {TABS.map((x) => (
          <button
            key={x}
            type="button"
            role="tab"
            className="tab"
            aria-selected={x === tab}
            tabIndex={x === tab ? 0 : -1}
            onClick={() => setTab(x)}
          >
            {t(`imageDetail.tabs.${x}`)}
            {x === "layers" && <span className="count">{d.history.length}</span>}
            {x === "env" && <span className="count">{d.env.length}</span>}
          </button>
        ))}
      </div>

      <div className="detail-body">
        {tab === "info" && <InfoTab detail={d} users={users} onOpenContainer={onOpenContainer} />}
        {tab === "layers" && <LayersTab detail={d} />}
        {tab === "env" && <EnvTab env={d.env} />}
      </div>
      {actions.dialogs}
    </div>
  );
}

function InfoTab({
  detail: d,
  users,
  onOpenContainer,
}: {
  detail: ImageDetail;
  users: ContainerSummary[];
  onOpenContainer: (id: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const list = (xs: string[]) => (xs.length ? xs.join("\n") : "—");
  const shell = (xs: string[]) => (xs.length ? JSON.stringify(xs) : "—");
  const rows: [string, string][] = [
    [t("imageDetail.fields.id"), d.id],
    [t("imageDetail.fields.tags"), list(d.tags)],
    [t("imageDetail.fields.digests"), list(d.digests)],
    [
      t("imageDetail.fields.created"),
      d.created ? `${new Date(d.created * 1000).toLocaleString(lang)} (${formatRelative(d.created, lang)})` : "—",
    ],
    [t("imageDetail.fields.size"), formatBytes(d.size, lang)],
    [t("imageDetail.fields.platform"), d.platform || "—"],
    [t("imageDetail.fields.entrypoint"), shell(d.entrypoint)],
    [t("imageDetail.fields.cmd"), shell(d.cmd)],
    [t("imageDetail.fields.workingDir"), d.workingDir ?? "/"],
    [t("imageDetail.fields.user"), d.user ?? "root"],
    [t("imageDetail.fields.exposedPorts"), d.exposedPorts.length ? d.exposedPorts.join(", ") : "—"],
    [t("imageDetail.fields.volumes"), list(d.volumes)],
    [t("imageDetail.fields.layers"), String(d.layerCount)],
  ];
  if (d.author) rows.push([t("imageDetail.fields.author"), d.author]);
  const labels = Object.entries(d.labels);

  return (
    <div className="mounts">
      <section className="ov-section">
        <h2>{t("imageDetail.usedBy", { count: users.length })}</h2>
        {users.length === 0 ? (
          <p className="faint small">{t("imageDetail.noneUsing")}</p>
        ) : (
          <div className="table-wrap">
            <table className="t">
              <thead>
                <tr>
                  <th scope="col">{t("containers.cols.name")}</th>
                  <th scope="col" style={{ width: "22%" }}>{t("containers.cols.status")}</th>
                  <th scope="col" style={{ width: "28%" }}>{t("imageDetail.viaTag")}</th>
                </tr>
              </thead>
              <tbody>
                {users.map((c) => (
                  <tr key={c.id}>
                    <th scope="row">
                      <button type="button" className="row-link" onClick={() => onOpenContainer(c.id)}>
                        {c.name}
                      </button>
                    </th>
                    <td>
                      <ContainerStateBadge state={c.state} exitCode={c.exitCode} />
                    </td>
                    <td className="mono muted">{c.image}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>

      <section className="ov-section">
        <h2>{t("imageDetail.config")}</h2>
        <dl className="kv">
          {rows.map(([k, v]) => (
            <div key={k}>
              <dt>{k}</dt>
              <dd className="mono pre-line">{v}</dd>
            </div>
          ))}
        </dl>
      </section>

      {labels.length > 0 && (
        <section className="ov-section">
          <h2>{t("detail.labels")}</h2>
          <dl className="kv">
            {labels.map(([k, v]) => (
              <div key={k}>
                <dt className="mono">{k}</dt>
                <dd className="mono">{v}</dd>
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

function LayersTab({ detail: d }: { detail: ImageDetail }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const max = Math.max(1, ...d.history.map((l) => l.size));
  return (
    <div className="env">
      <div className="env-bar">
        <span className="faint small">
          {t("imageDetail.layersNote", { count: d.layerCount, steps: d.history.length })}
        </span>
      </div>
      <div className="table-wrap">
        <table className="t layers">
          <thead>
            <tr>
              <th scope="col">{t("imageDetail.step")}</th>
              <th scope="col" style={{ width: "18%" }} className="num">
                {t("imageDetail.stepSize")}
              </th>
              <th scope="col" style={{ width: "14%" }}>{t("imageDetail.stepCreated")}</th>
            </tr>
          </thead>
          <tbody>
            {d.history.map((l, i) => (
              <tr key={i}>
                <th scope="row" className="mono wrap-any step-cmd" title={l.comment ?? undefined}>
                  {l.createdBy || <span className="faint">—</span>}
                </th>
                <td className="num">
                  {l.size > 0 ? (
                    <span className="layer-size">
                      <span className="layer-bar" style={{ width: `${(l.size / max) * 100}%` }} aria-hidden="true" />
                      {formatBytes(l.size, lang)}
                    </span>
                  ) : (
                    <span className="faint">0 B</span>
                  )}
                </td>
                <td className="muted">{l.created ? formatRelative(l.created, lang) : "—"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, PortForward, ServerId, ServerListItem } from "../api/types";
import { localAddress, targetText } from "../lib/forwards";
import { ForwardDialog } from "./ForwardDialog";
import { Icon } from "./Icon";
import { RowMenu } from "./RowMenu";
import { ConnectionDot } from "./Status";

const STATE_TONE = { off: "off", waiting: "warn", listening: "ok", failed: "danger" } as const;

/** Shared with the sidebar, which shows how many are open. */
export function useForwards() {
  return useQuery({
    queryKey: ["forwards"],
    queryFn: api.listPortForwards,
    // Local read: connection counts and errors change by themselves.
    refetchInterval: 3_000,
  });
}

interface Props {
  servers: ServerListItem[];
  /** Preselected for a new forward. */
  serverId: ServerId | null;
  onSelectServer: (id: ServerId) => void;
}

/** Port forwards of all servers. */
export function ForwardsView({ servers, serverId, onSelectServer }: Props) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [dialog, setDialog] = useState<{ editing: PortForward | null } | null>(null);
  const [copied, setCopied] = useState<number | null>(null);
  const forwards = useForwards();
  const refresh = () => queryClient.invalidateQueries({ queryKey: ["forwards"] });

  const enable = useMutation({
    mutationFn: ({ id, enabled }: { id: number; enabled: boolean }) => api.enablePortForward(id, enabled),
    onSettled: refresh,
  });
  const remove = useMutation({
    mutationFn: (id: number) => api.deletePortForward(id),
    onSettled: refresh,
  });
  const busy = enable.isPending || remove.isPending;

  const errorText = (e: { code: string; message: string }) => {
    const key = `errors.${e.code}`;
    return t(key) !== key ? t(key) : e.message;
  };
  const copy = async (f: PortForward) => {
    try {
      await navigator.clipboard.writeText(localAddress(f));
      setCopied(f.id);
      setTimeout(() => setCopied((id) => (id === f.id ? null : id)), 1500);
    } catch {
      // The address is on screen and can be selected.
    }
  };
  const failure = (enable.error ?? remove.error) as unknown as CommandError | null;

  return (
    <>
      <header className="server-header">
        <div className="title">
          <h1>{t("forwards.title")}</h1>
          <div className="sub">{t("forwards.intro")}</div>
        </div>
        <button
          type="button"
          className="btn btn-primary"
          disabled={servers.length === 0}
          onClick={() => setDialog({ editing: null })}
        >
          <Icon name="plus" />
          {t("forwards.add")}
        </button>
      </header>
      <div className="main-scroll">
        <div className="groups forwards">
          {failure && (
            <p className="form-error" role="alert">
              {errorText(failure)}
            </p>
          )}
          {forwards.error ? (
            <div className="empty" role="alert">
              <p>{errorText(forwards.error as unknown as CommandError)}</p>
              <p>
                <button type="button" className="btn" onClick={() => void forwards.refetch()}>
                  {t("errors.retry")}
                </button>
              </p>
            </div>
          ) : !forwards.data ? (
            <p className="empty">{t("loading")}</p>
          ) : forwards.data.length === 0 ? (
            <div className="empty">
              <h2>{t("forwards.noneTitle")}</h2>
              <p>{t("forwards.none")}</p>
            </div>
          ) : (
            <section className="group" aria-label={t("forwards.title")}>
              <div className="table-wrap">
                <table className="t">
                  <thead>
                    <tr>
                      <th scope="col" style={{ width: "180px" }}>{t("forwards.cols.local")}</th>
                      <th scope="col">{t("forwards.cols.target")}</th>
                      <th scope="col" style={{ width: "16%" }}>{t("forwards.cols.server")}</th>
                      <th scope="col" style={{ width: "24%" }}>{t("forwards.cols.state")}</th>
                      <th scope="col" style={{ width: "94px" }}>
                        <span className="sr-only">{t("forwards.cols.toggle")}</span>
                      </th>
                      <th scope="col" style={{ width: "58px" }}>
                        <span className="sr-only">{t("images.cols.actions")}</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {forwards.data.map((f) => {
                      const server = servers.find((s) => s.profile.id === f.serverId);
                      const address = localAddress(f);
                      return (
                        <tr key={f.id}>
                          <th scope="row" className="mono">
                            <span className="name-cell">
                              {address}
                              <button
                                type="button"
                                className="btn btn-icon"
                                aria-label={t("forwards.copy", { address })}
                                title={t("forwards.copy", { address })}
                                onClick={() => void copy(f)}
                              >
                                <Icon name={copied === f.id ? "check" : "copy"} />
                              </button>
                            </span>
                          </th>
                          <td className="mono forward-target">
                            {targetText(f.target)}
                            {f.target.kind === "container" && (
                              <div className="faint small forward-kind">{t("forwards.container")}</div>
                            )}
                          </td>
                          <td>
                            <span className="name-cell">
                              {server && <ConnectionDot connection={server.connection} />}
                              <button type="button" className="row-link" onClick={() => onSelectServer(f.serverId)}>
                                {server?.profile.name ?? f.serverId}
                              </button>
                            </span>
                          </td>
                          <td className="forward-state">
                            <span className={`state state-${STATE_TONE[f.state]}`}>
                              <span aria-hidden="true" className={`dot dot-${STATE_TONE[f.state]}`} />
                              {t(`forwards.state.${f.state}`)}
                              {f.connections > 0 && ` · ${t("forwards.connections", { count: f.connections })}`}
                            </span>
                            {f.error && (
                              <div className="danger-text small" title={f.error.message}>
                                {errorText(f.error)}
                              </div>
                            )}
                          </td>
                          <td>
                            <button
                              type="button"
                              className="btn btn-sm"
                              disabled={busy}
                              aria-label={t(f.enabled ? "forwards.turnOffOf" : "forwards.turnOnOf", { address })}
                              onClick={() => enable.mutate({ id: f.id, enabled: !f.enabled })}
                            >
                              {t(f.enabled ? "forwards.turnOff" : "forwards.turnOn")}
                            </button>
                          </td>
                          <td>
                            <RowMenu
                              label={t("images.actionsFor", { name: address })}
                              disabled={busy}
                              items={[
                                ...(f.state === "failed"
                                  ? [
                                      {
                                        label: t("errors.retry"),
                                        onClick: () => enable.mutate({ id: f.id, enabled: true }),
                                      },
                                    ]
                                  : []),
                                { label: t("server.edit"), onClick: () => setDialog({ editing: f }) },
                                {
                                  label: t("actions.verbs.remove"),
                                  danger: true,
                                  onClick: () => remove.mutate(f.id),
                                },
                              ]}
                            />
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            </section>
          )}
          <p className="faint small">{t("forwards.note")}</p>
        </div>
      </div>
      {dialog && (
        <ForwardDialog
          servers={servers}
          initialServer={serverId}
          editing={dialog.editing}
          others={(forwards.data ?? []).filter((f) => f.id !== dialog.editing?.id)}
          onClose={() => setDialog(null)}
          onSaved={() => {
            setDialog(null);
            void refresh();
          }}
        />
      )}
    </>
  );
}

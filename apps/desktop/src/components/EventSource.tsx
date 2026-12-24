import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, ServerId } from "../api/types";
import { type EventSourceKind, readEventSource, writeEventSource } from "../lib/eventSource";
import { ModalDialog } from "./Modal";

/**
 * Where the Events screen reads from: the daemon's memory, or the events a
 * small recorder container saves on the server. Picking "stored" on a server
 * without the recorder asks before installing it.
 */
export function useEventSource({
  serverId,
  production,
  onChanged,
}: {
  serverId: ServerId;
  production: boolean;
  /** The recorder was installed, started or removed. */
  onChanged: () => void;
}) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [source, setSource] = useState(() => readEventSource(serverId));
  const [dialog, setDialog] = useState<"install" | "remove" | null>(null);
  const [checkError, setCheckError] = useState<CommandError | null>(null);
  const [checking, setChecking] = useState(false);

  const status = useQuery({
    queryKey: ["eventStore", serverId],
    queryFn: () => api.eventStoreStatus(serverId),
    enabled: source === "stored",
    refetchInterval: 30_000,
  });

  const pick = (next: EventSourceKind) => {
    writeEventSource(serverId, next);
    setSource(next);
  };

  const refresh = () => {
    for (const key of ["eventStore", "events", "containers", "overview", "volumes", "images"]) {
      void queryClient.invalidateQueries({ queryKey: [key, serverId] });
    }
  };

  const install = useMutation({
    mutationFn: () => api.installEventStore(serverId),
    onSuccess: (s) => {
      queryClient.setQueryData(["eventStore", serverId], s);
      setDialog(null);
      pick("stored");
      onChanged();
    },
    onSettled: refresh,
  });

  const remove = useMutation({
    mutationFn: (deleteEvents: boolean) => api.removeEventStore(serverId, deleteEvents),
    onSuccess: () => {
      setDialog(null);
      pick("ram");
    },
    onSettled: refresh,
  });

  const select = async (next: EventSourceKind) => {
    setCheckError(null);
    if (next === source) return;
    if (next === "ram") {
      pick("ram");
      return;
    }
    setChecking(true);
    try {
      const s = await queryClient.fetchQuery({
        queryKey: ["eventStore", serverId],
        queryFn: () => api.eventStoreStatus(serverId),
      });
      if (s.state === "missing") {
        install.reset();
        setDialog("install");
      } else {
        pick("stored");
      }
    } catch (e) {
      setCheckError(e as CommandError);
    } finally {
      setChecking(false);
    }
  };

  const state = source === "stored" ? status.data?.state : undefined;
  const installError = install.error as unknown as CommandError | null;
  const removeError = remove.error as unknown as CommandError | null;

  const banner = checkError ? (
    <div className="banner banner-danger" role="alert">
      <span>{t("eventSource.checkFailed", { message: checkError.message })}</span>
    </div>
  ) : state === "stopped" || state === "failing" ? (
    <div className="banner banner-warn" role="status">
      <span>
        {state === "stopped"
          ? t("eventSource.stopped")
          : t("eventSource.failing", { message: status.data?.error ?? "" })}
        {installError && !dialog && <> {installError.message}</>}
      </span>
      <span className="spacer" />
      <button type="button" className="btn btn-sm" disabled={install.isPending} onClick={() => install.mutate()}>
        {install.isPending ? t("actions.working") : t("eventSource.restart")}
      </button>
    </div>
  ) : null;

  const dialogs = (
    <>
      {dialog === "install" && (
        <ModalDialog
          title={t("eventSource.installTitle")}
          busy={install.isPending}
          onClose={() => setDialog(null)}
          onSubmit={(e) => {
            e.preventDefault();
            install.mutate();
          }}
          footer={
            <>
              {install.isPending && <span className="muted small">{t("eventSource.installing")}</span>}
              <span className="spacer" />
              <button
                type="button"
                className="btn btn-lg"
                autoFocus
                disabled={install.isPending}
                onClick={() => setDialog(null)}
              >
                {t("actions.cancel")}
              </button>
              <button type="submit" className="btn btn-lg btn-primary" disabled={install.isPending}>
                {t("eventSource.install")}
              </button>
            </>
          }
        >
          {production && <p className="warn-text">{t("actions.productionWarning")}</p>}
          <p>{t("eventSource.installBody")}</p>
          <ul className="event-source-list">
            <li>{t("eventSource.makesContainer")}</li>
            <li>{t("eventSource.makesVolume")}</li>
            <li>{t("eventSource.pullsImage")}</li>
          </ul>
          <p className="warn-text">{t("eventSource.socketWarning")}</p>
          {status.data?.hasVolume && <p className="muted">{t("eventSource.keptFound")}</p>}
          {installError && (
            <p className="form-error" role="alert">
              {t("eventSource.installFailed", { message: installError.message })}
            </p>
          )}
        </ModalDialog>
      )}
      {dialog === "remove" && (
        <RemoveDialog
          production={production}
          pending={remove.isPending}
          error={removeError}
          onCancel={() => setDialog(null)}
          onConfirm={(deleteEvents) => remove.mutate(deleteEvents)}
        />
      )}
    </>
  );

  return {
    stored: source === "stored",
    source,
    select: (next: EventSourceKind) => void select(next),
    checking,
    banner,
    dialogs,
    askInstall: () => {
      install.reset();
      setDialog("install");
    },
    askRemove: () => {
      remove.reset();
      setDialog("remove");
    },
  };
}

function RemoveDialog({
  production,
  pending,
  error,
  onCancel,
  onConfirm,
}: {
  production: boolean;
  pending: boolean;
  error: CommandError | null;
  onCancel: () => void;
  onConfirm: (deleteEvents: boolean) => void;
}) {
  const { t } = useTranslation();
  const [deleteEvents, setDeleteEvents] = useState(false);
  return (
    <ModalDialog
      title={t("eventSource.removeTitle")}
      busy={pending}
      onClose={onCancel}
      onSubmit={(e) => {
        e.preventDefault();
        onConfirm(deleteEvents);
      }}
      footer={
        <>
          <span className="spacer" />
          <button type="button" className="btn btn-lg" autoFocus disabled={pending} onClick={onCancel}>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-danger" disabled={pending}>
            {pending ? t("actions.working") : t("eventSource.remove")}
          </button>
        </>
      }
    >
      {production && <p className="warn-text">{t("actions.productionWarning")}</p>}
      <p>{t("eventSource.removeBody")}</p>
      <label className="check">
        <input type="checkbox" checked={deleteEvents} onChange={(e) => setDeleteEvents(e.target.checked)} />
        {t("eventSource.deleteEvents")}
      </label>
      {deleteEvents && <p className="warn-text">{t("eventSource.deleteWarning")}</p>}
      {error && (
        <p className="form-error" role="alert">
          {error.message}
        </p>
      )}
    </ModalDialog>
  );
}

import { useMutation, useQuery } from "@tanstack/react-query";
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, PortForward, ServerId, ServerListItem } from "../api/types";
import { parsePort, suggestLocalPort, tcpPorts } from "../lib/forwards";
import { ModalDialog } from "./Modal";
import { Select } from "./Select";

interface Props {
  servers: ServerListItem[];
  initialServer: ServerId | null;
  editing: PortForward | null;
  /** The other forwards, to warn about a local port used twice. */
  others: PortForward[];
  onClose: () => void;
  onSaved: () => void;
}

type Kind = PortForward["target"]["kind"];
const KINDS: Kind[] = ["container", "host"];

export function ForwardDialog({ servers, initialServer, editing, others, onClose, onSaved }: Props) {
  const { t } = useTranslation();
  const uid = useId();
  const [serverId, setServerId] = useState(editing?.serverId ?? initialServer ?? servers[0].profile.id);
  const [kind, setKind] = useState<Kind>(editing?.target.kind ?? "container");
  const [host, setHost] = useState(editing?.target.kind === "host" ? editing.target.host : "127.0.0.1");
  /** `null`: not chosen yet, the first running container. */
  const [picked, setPicked] = useState(editing?.target.kind === "container" ? editing.target.name : null);
  /** `null`: not typed yet, follows the container's own port. */
  const [typedPort, setTypedPort] = useState(editing ? String(editing.target.port) : null);
  /** `null`: not typed yet, follows the target port. */
  const [typedLocal, setTypedLocal] = useState(editing ? String(editing.localPort) : null);

  const connected = servers.find((s) => s.profile.id === serverId)?.connection.state === "connected";
  const groups = useQuery({
    queryKey: ["containers", serverId],
    queryFn: () => api.listContainerGroups(serverId),
    enabled: connected,
  });
  const running = (groups.data ?? []).flatMap((g) => g.containers).filter((c) => c.state === "running");
  // Those that offer a port first.
  const containers = [...running].sort((a, b) => Number(tcpPorts(b).length > 0) - Number(tcpPorts(a).length > 0));
  const container = picked ?? containers[0]?.name ?? "";
  const options = containers.map((c) => ({ value: c.name, label: c.name }));
  // One that is stopped or gone stays selected while editing.
  if (picked && !containers.some((c) => c.name === picked)) options.unshift({ value: picked, label: picked });

  const ports = kind === "container" ? tcpPorts(containers.find((c) => c.name === container)) : [];
  const portText = typedPort ?? (ports.length > 0 ? String(ports[0]) : "");
  const port = parsePort(portText);
  const localText = typedLocal ?? (port ? String(suggestLocalPort(port, others)) : "");
  const local = parsePort(localText);
  const clash = others.find((f) => f.localPort === local && f.enabled);

  const save = useMutation({
    mutationFn: (input: Parameters<typeof api.savePortForward>[0]) => api.savePortForward(input),
    onSuccess: onSaved,
  });
  const error = save.error as unknown as CommandError | null;
  const errorText = (e: CommandError) => {
    if (e.code === "invalid" && e.field === "host") return t("forwards.hostInvalid");
    if (e.code === "invalid" && e.field === "container") return t("forwards.containerInvalid");
    const key = `errors.${e.code}`;
    return t(key) !== key ? t(key) : e.message;
  };
  const ready = port != null && local != null && (kind === "host" ? host.trim() : container.trim()) !== "";

  const portField = (label: string, value: string, onChange: (v: string) => void, list?: string) => (
    <label className="field">
      <span>{label}</span>
      <input
        className="mono"
        inputMode="numeric"
        value={value}
        list={list}
        onChange={(e) => onChange(e.target.value)}
        aria-invalid={value !== "" && parsePort(value) == null}
        placeholder="1–65535"
        autoComplete="off"
      />
    </label>
  );

  return (
    <ModalDialog
      title={editing ? t("forwards.editTitle") : t("forwards.add")}
      busy={save.isPending}
      onClose={onClose}
      onSubmit={(e) => {
        e.preventDefault();
        if (!ready || save.isPending) return;
        save.mutate({
          id: editing?.id ?? null,
          serverId,
          localPort: local,
          target: kind === "host" ? { kind, host: host.trim(), port } : { kind, name: container.trim(), port },
        });
      }}
      footer={
        <>
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onClose} disabled={save.isPending}>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-primary" disabled={!ready || save.isPending}>
            {save.isPending ? t("actions.working") : editing ? t("registry.save") : t("forwards.submit")}
          </button>
        </>
      }
    >
      <div className="field">
        <span id={`${uid}-server`}>{t("forwards.cols.server")}</span>
        <Select
          aria-labelledby={`${uid}-server`}
          value={serverId}
          disabled={editing != null}
          options={servers.map((s) => ({ value: s.profile.id, label: s.profile.name }))}
          onChange={(id) => {
            setServerId(id);
            setPicked(null);
          }}
        />
        {!connected && <span className="hint">{t("forwards.serverOffline")}</span>}
      </div>
      <div className="field">
        <span id={`${uid}-kind`}>{t("forwards.targetKind")}</span>
        <div className="segmented" role="group" aria-labelledby={`${uid}-kind`}>
          {KINDS.map((k) => (
            <button key={k} type="button" aria-pressed={kind === k} onClick={() => setKind(k)}>
              {t(`forwards.kinds.${k}`)}
            </button>
          ))}
        </div>
      </div>
      <div className="grid-forward">
        {kind === "host" ? (
          <label className="field">
            <span>{t("forwards.host")}</span>
            <input
              className="mono"
              value={host}
              onChange={(e) => setHost(e.target.value)}
              spellCheck={false}
              autoCapitalize="off"
              autoComplete="off"
            />
          </label>
        ) : options.length > 0 ? (
          <div className="field">
            <span id={`${uid}-container`}>{t("forwards.container")}</span>
            <Select
              aria-labelledby={`${uid}-container`}
              value={container}
              options={options}
              onChange={(name) => {
                setPicked(name);
                // Ports of the previous container mean nothing here.
                setTypedPort(null);
              }}
            />
          </div>
        ) : (
          <label className="field">
            <span>{t("forwards.containerName")}</span>
            <input
              className="mono"
              value={container}
              onChange={(e) => setPicked(e.target.value)}
              spellCheck={false}
              autoCapitalize="off"
              autoComplete="off"
            />
          </label>
        )}
        {portField(t("forwards.targetPort"), portText, setTypedPort, `${uid}-ports`)}
        <datalist id={`${uid}-ports`}>
          {ports.map((p) => (
            <option key={p} value={p} />
          ))}
        </datalist>
      </div>
      <p className="faint small">{t(`forwards.kindHelp.${kind}`)}</p>
      <div className="grid-forward">
        {portField(t("forwards.localPort"), localText, setTypedLocal)}
      </div>
      {local != null && <p className="faint small">{t("forwards.connectTo", { address: `127.0.0.1:${local}` })}</p>}
      {clash && (
        <p className="warn-text" role="status">
          {t("forwards.clash", { port: clash.localPort })}
        </p>
      )}
      {error && (
        <p className="form-error" role="alert">
          {errorText(error)}
        </p>
      )}
    </ModalDialog>
  );
}

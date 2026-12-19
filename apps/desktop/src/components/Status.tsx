import { useTranslation } from "react-i18next";

import type { ConnectionState, ContainerState } from "../api/types";

type Tone = "ok" | "warn" | "danger" | "off";

const dotClass: Record<Tone, string> = {
  ok: "dot dot-ok",
  warn: "dot dot-warn",
  danger: "dot dot-danger",
  off: "dot dot-off",
};

export function connectionTone(c: ConnectionState): Tone {
  switch (c.state) {
    case "connected":
      return "ok";
    case "connecting":
    case "reconnecting":
      return "warn";
    case "failed":
      return "danger";
    case "disconnected":
      return "off";
  }
}

export function useConnectionLabel() {
  const { t } = useTranslation();
  return (c: ConnectionState) =>
    c.state === "connected" ? t("conn.connected", { ms: c.latencyMs }) : t(`conn.${c.state}`);
}

/** Dot only (the label is shown next to it by the caller). */
export function ConnectionDot({ connection }: { connection: ConnectionState }) {
  return <span aria-hidden="true" className={dotClass[connectionTone(connection)]} />;
}

export function ConnectionPill({ connection }: { connection: ConnectionState }) {
  const label = useConnectionLabel();
  const tone = connectionTone(connection);
  return (
    <span className={`pill pill-${tone}`}>
      <span aria-hidden="true" className={dotClass[tone]} />
      {label(connection)}
    </span>
  );
}

function containerTone(s: ContainerState, exitCode: number | null): Tone {
  switch (s) {
    case "running":
      return "ok";
    case "restarting":
    case "paused":
    case "removing":
      return "warn";
    case "dead":
      return "danger";
    case "exited":
      return exitCode != null && exitCode !== 0 ? "danger" : "off";
    default:
      return "off";
  }
}

export function ContainerDot({
  state,
  exitCode,
}: {
  state: ContainerState;
  exitCode: number | null;
}) {
  return <span aria-hidden="true" className={dotClass[containerTone(state, exitCode)]} />;
}

export function ContainerStateBadge({
  state,
  exitCode,
}: {
  state: ContainerState;
  exitCode: number | null;
}) {
  const { t } = useTranslation();
  const tone = containerTone(state, exitCode);
  const label =
    state === "exited"
      ? exitCode != null
        ? t("state.exited", { code: exitCode })
        : t("state.exitedNoCode")
      : t(`state.${state}`);
  return (
    <span className={`state state-${tone}`}>
      <span aria-hidden="true" className={dotClass[tone]} />
      {label}
    </span>
  );
}

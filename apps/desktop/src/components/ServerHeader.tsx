import { useTranslation } from "react-i18next";

import type { ServerOverview } from "../api/types";
import { Icon } from "./Icon";
import { ConnectionPill } from "./Status";

interface Props {
  overview: ServerOverview;
  onDisconnect: () => void;
  disconnecting: boolean;
  onEdit: () => void;
  /** The SSH terminal panel is shown. */
  terminalShown: boolean;
  /** Number of open SSH terminal tabs for this server. */
  terminalCount: number;
  onToggleTerminal: () => void;
}

const TERM_SHORTCUT = "Ctrl+`";

export function ServerHeader({
  overview,
  onDisconnect,
  disconnecting,
  onEdit,
  terminalShown,
  terminalCount,
  onToggleTerminal,
}: Props) {
  const { t } = useTranslation();
  const { profile, connection, info } = overview;

  const parts = [overview.address];
  if (info) parts.push(`Docker ${info.dockerVersion}`, info.os);
  if (info?.composeVersion) parts.push(`Compose ${info.composeVersion}`);
  if (connection.state === "connected") parts.push(t(`transport.${connection.transport}`));

  return (
    <header className="server-header">
      <div className="title">
        <div className="title-row">
          <h1>{profile.name}</h1>
          <ConnectionPill connection={connection} />
          {profile.production && <span className="tag-prod">{t("server.production")}</span>}
        </div>
        <div className="sub mono">{parts.join(" · ")}</div>
      </div>
      <div className="actions header-actions">
        <IconButton
          label={overview.builtin ? t("server.editBuiltin") : t("server.edit")}
          icon="edit"
          onClick={onEdit}
          disabled={overview.builtin}
        />
        {connection.state === "connected" && (
          <>
            <IconButton
              label={t("server.disconnect")}
              icon="power"
              onClick={onDisconnect}
              disabled={disconnecting}
            />
            <IconButton
              label={`${t("server.terminal")} (${TERM_SHORTCUT})`}
              icon="terminal"
              onClick={onToggleTerminal}
              pressed={terminalShown}
              indicator={terminalCount > 0 && !terminalShown}
            />
            <button
              className="btn btn-sm"
              type="button"
              disabled
              title={t("comingSoon.short")}
            >
              <Icon name="play" size={12} />
              {t("server.run")}
              <span className="soon">{t("comingSoon.badge")}</span>
            </button>
          </>
        )}
      </div>
    </header>
  );
}

function IconButton({
  label,
  icon,
  onClick,
  disabled,
  pressed,
  indicator,
}: {
  label: string;
  icon: "edit" | "power" | "terminal";
  onClick?: () => void;
  disabled?: boolean;
  pressed?: boolean;
  indicator?: boolean;
}) {
  return (
    <button
      className={`btn btn-sm btn-square${pressed ? " active" : ""}${indicator ? " has-bg" : ""}`}
      aria-pressed={pressed}
      type="button"
      title={label}
      aria-label={label}
      onClick={onClick}
      disabled={disabled}
    >
      <Icon name={icon} size={15} />
    </button>
  );
}

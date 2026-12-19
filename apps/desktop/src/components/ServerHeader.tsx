import { useTranslation } from "react-i18next";

import type { ServerOverview } from "../api/types";
import { ConnectionPill } from "./Status";

export function ServerHeader({ overview }: { overview: ServerOverview }) {
  const { t } = useTranslation();
  const { profile, connection, info } = overview;

  const parts = [overview.address];
  if (info) parts.push(`Docker ${info.dockerVersion}`, info.os);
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
      {connection.state === "connected" && (
      <div className="actions">
        <button className="btn" type="button">
          {t("server.terminal")}
        </button>
        <button className="btn" type="button">
          {t("server.prune")}
        </button>
        <button className="btn btn-primary" type="button">
          {t("server.run")}
        </button>
      </div>
      )}
    </header>
  );
}

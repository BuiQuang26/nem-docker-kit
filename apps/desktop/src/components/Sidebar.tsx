import { useTranslation } from "react-i18next";

import type { ServerId, ServerListItem } from "../api/types";
import { LANGUAGES } from "../i18n";
import { Icon } from "./Icon";
import { ConnectionDot } from "./Status";

interface Props {
  servers: ServerListItem[];
  selectedId: ServerId | null;
  onSelect: (id: ServerId) => void;
  onAdd: () => void;
}

export function Sidebar({ servers, selectedId, onSelect, onAdd }: Props) {
  const { t, i18n } = useTranslation();

  // Keep the order groups first appear in (profiles are stored in user order).
  const groups = new Map<string, ServerListItem[]>();
  for (const s of servers) {
    const key = s.profile.group || t("sidebar.noGroup");
    groups.set(key, [...(groups.get(key) ?? []), s]);
  }

  const meta = (s: ServerListItem) => {
    switch (s.connection.state) {
      case "connected":
        return <span className="meta">{s.containerCount ?? ""}</span>;
      case "reconnecting":
      case "connecting":
        return <span className="meta warn">{t(`conn.${s.connection.state}`)}</span>;
      default:
        return <span className="meta">{t(`conn.${s.connection.state}`)}</span>;
    }
  };

  return (
    <nav className="sidebar" aria-label={t("sidebar.label")}>
      <div className="brand">
        <span className="brand-mark" aria-hidden="true">
          N
        </span>
        {t("app.name")}
      </div>

      <button className="btn cmdk" type="button">
        <span>{t("sidebar.search")}</span>
        <span className="kbd">{navigator.userAgent.includes("Mac") ? "⌘K" : "Ctrl K"}</span>
      </button>

      <div>
        {servers.length === 0 && <p className="sidebar-empty">{t("sidebar.empty")}</p>}
        {[...groups].map(([group, items]) => (
          <div key={group}>
            <div className="server-group-title">{group}</div>
            {items.map((s) => (
              <button
                key={s.profile.id}
                type="button"
                className="server-item"
                aria-current={s.profile.id === selectedId}
                onClick={() => onSelect(s.profile.id)}
              >
                <ConnectionDot connection={s.connection} />
                <span className="name">{s.profile.name}</span>
                {meta(s)}
              </button>
            ))}
          </div>
        ))}
      </div>

      <button className="btn add-server" type="button" onClick={onAdd}>
        <Icon name="plus" />
        {t("sidebar.addServer")}
      </button>

      <div className="sidebar-footer">
        <button type="button" className="server-item">
          {t("sidebar.portForwards")}
        </button>
        <button type="button" className="server-item">
          {t("sidebar.audit")}
        </button>
        <button type="button" className="server-item">
          {t("sidebar.settings")}
        </button>
        <label className="sr-only" htmlFor="lang">
          {t("sidebar.language")}
        </label>
        <select
          id="lang"
          className="lang-select"
          value={i18n.resolvedLanguage}
          onChange={(e) => void i18n.changeLanguage(e.target.value)}
        >
          {LANGUAGES.map((l) => (
            <option key={l.code} value={l.code}>
              {l.label}
            </option>
          ))}
        </select>
      </div>
    </nav>
  );
}

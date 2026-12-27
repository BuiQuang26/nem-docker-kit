import { useTranslation } from "react-i18next";

import type { ServerId, ServerListItem } from "../api/types";
import { LANGUAGES } from "../i18n";
import { BrandLogo } from "./BrandLogo";
import { useForwards } from "./ForwardsView";
import { Icon } from "./Icon";
import { Select } from "./Select";
import { ConnectionDot } from "./Status";

interface Props {
  servers: ServerListItem[];
  selectedId: ServerId | null;
  onSelect: (id: ServerId) => void;
  onAdd: () => void;
  onSearch: () => void;
  /** The Port forwarding page is shown, instead of a server. */
  forwardsShown: boolean;
  onForwards: () => void;
}

export function Sidebar({ servers, selectedId, onSelect, onAdd, onSearch, forwardsShown, onForwards }: Props) {
  const { t, i18n } = useTranslation();
  const openForwards = useForwards().data?.filter((f) => f.state === "listening").length ?? 0;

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
          <BrandLogo size={28} />
        </span>
        {t("app.name")}
      </div>

      <button
        className="btn cmdk"
        type="button"
        onClick={onSearch}
      >
        <span className="cmdk-label">
          <Icon name="search" size={14} />
          <span>{t("sidebar.search")}</span>
        </span>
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
                aria-current={!forwardsShown && s.profile.id === selectedId}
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
        <button type="button" className="server-item" aria-current={forwardsShown} onClick={onForwards}>
          <span>{t("sidebar.portForwards")}</span>
          {openForwards > 0 && <span className="meta">{openForwards}</span>}
        </button>
        <button type="button" className="server-item" disabled title={t("comingSoon.short")}>
          <span>{t("sidebar.audit")}</span>
          <span className="soon">{t("comingSoon.badge")}</span>
        </button>
        <button type="button" className="server-item" disabled title={t("comingSoon.short")}>
          <span>{t("sidebar.settings")}</span>
          <span className="soon">{t("comingSoon.badge")}</span>
        </button>
        <label className="sr-only" htmlFor="lang">
          {t("sidebar.language")}
        </label>
        <Select
          id="lang"
          variant="sidebar"
          className="lang-select"
          value={i18n.resolvedLanguage ?? "vi"}
          options={LANGUAGES.map((l) => ({ value: l.code, label: l.label }))}
          onChange={(lng) => void i18n.changeLanguage(lng)}
        />
      </div>
    </nav>
  );
}

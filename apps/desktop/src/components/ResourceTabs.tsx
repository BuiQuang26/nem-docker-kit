import { useTranslation } from "react-i18next";

import { onTabListKeyDown } from "../lib/tablist";

export const TABS = [
  "overview",
  "containers",
  "images",
  "volumes",
  "networks",
  "compose",
  "events",
] as const;
export type Tab = (typeof TABS)[number];

interface Props {
  active: Tab;
  onChange: (tab: Tab) => void;
  counts: Partial<Record<Tab, number>>;
}

export function ResourceTabs({ active, onChange, counts }: Props) {
  const { t } = useTranslation();
  return (
    <div
      className="tabs"
      role="tablist"
      aria-label={t("tabs.label")}
      onKeyDown={(e) => onTabListKeyDown(e, TABS, active, onChange)}
    >
      {TABS.map((tab) => (
        <button
          key={tab}
          type="button"
          role="tab"
          className="tab"
          aria-selected={tab === active}
          tabIndex={tab === active ? 0 : -1}
          onClick={() => onChange(tab)}
        >
          {t(`tabs.${tab}`)}
          {counts[tab] != null && <span className="count">{counts[tab]}</span>}
        </button>
      ))}
    </div>
  );
}

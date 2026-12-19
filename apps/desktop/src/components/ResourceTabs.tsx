import { useTranslation } from "react-i18next";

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
    <div className="tabs" role="tablist" aria-label={t("tabs.label")}>
      {TABS.map((tab) => (
        <button
          key={tab}
          type="button"
          role="tab"
          className="tab"
          aria-selected={tab === active}
          onClick={() => onChange(tab)}
        >
          {t(`tabs.${tab}`)}
          {counts[tab] != null && <span className="count">{counts[tab]}</span>}
        </button>
      ))}
    </div>
  );
}

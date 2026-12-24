import { useTranslation } from "react-i18next";

import { formatBytes } from "../lib/format";
import { type Transfer, cancelTransfer, dismissTransfer, useTransfers } from "../lib/transfers";
import { Icon } from "./Icon";

/** File copies under way and just finished, under every screen. */
export function TransferBar() {
  const { t } = useTranslation();
  const list = useTransfers();
  if (list.length === 0) return null;
  return (
    <section className="transfers" aria-label={t("files.transfers")}>
      {list.map((x) => (
        <Row key={x.id} item={x} />
      ))}
    </section>
  );
}

function Row({ item: x }: { item: Transfer }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.resolvedLanguage ?? "vi";
  const active = x.state === "running" || x.state === "queued";
  const pct = x.total ? Math.min(100, (x.done / x.total) * 100) : null;
  const known = x.error ? t(`errors.${x.error.code}`, { defaultValue: "" }) : "";

  const status = () => {
    switch (x.state) {
      case "queued":
        return t("files.queued");
      case "running":
        return x.total
          ? `${formatBytes(x.done, lang)} / ${formatBytes(x.total, lang)}`
          : formatBytes(x.done, lang);
      case "done":
        return x.savedTo ? t("files.savedTo", { path: x.savedTo }) : t("files.uploaded");
      case "cancelled":
        return t("files.cancelled");
      case "failed":
        return [known, x.error?.message].filter(Boolean).join(" ");
    }
  };
  // The daemon writes in place, so a broken upload leaves what arrived.
  const partial = x.kind === "upload" && x.done > 0 && (x.state === "cancelled" || x.state === "failed");

  return (
    <div className={`transfer transfer-${x.state}`} role={x.state === "failed" ? "alert" : undefined}>
      <Icon name={x.kind === "download" ? "download" : "upload"} />
      <span className="transfer-name">
        <span className="mono">{x.name}</span> <span className="faint small">{x.container}</span>
      </span>
      {active && pct != null && (
        <div
          className="meter"
          role="progressbar"
          aria-label={x.name}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(pct)}
        >
          <div className="meter-fill" style={{ width: `${pct}%` }} />
        </div>
      )}
      <span className="transfer-status small">
        {status()}
        {partial && ` ${t("files.partialUpload")}`}
      </span>
      <button
        type="button"
        className="btn btn-sm"
        aria-label={`${active ? t("actions.cancel") : t("actions.dismiss")}: ${x.name}`}
        onClick={() => (active ? cancelTransfer(x.id) : dismissTransfer(x.id))}
      >
        {active ? t("actions.cancel") : t("actions.dismiss")}
      </button>
    </div>
  );
}

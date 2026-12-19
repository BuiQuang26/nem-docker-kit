import type { PortMapping } from "../api/types";

export function formatBytes(bytes: number, locale: string): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  const digits = v >= 100 || i === 0 ? 0 : 1;
  return `${v.toLocaleString(locale, { maximumFractionDigits: digits })} ${units[i]}`;
}

export function formatPercent(value: number, locale: string): string {
  return `${value.toLocaleString(locale, { minimumFractionDigits: 1, maximumFractionDigits: 1 })}%`;
}

/** "3 ngày trước" / "3 days ago" from a unix timestamp (seconds). */
export function formatRelative(unixSeconds: number, locale: string, nowMs = Date.now()): string {
  const diff = unixSeconds - Math.floor(nowMs / 1000);
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: "auto" });
  const abs = Math.abs(diff);
  if (abs < 60) return rtf.format(diff, "second");
  if (abs < 3600) return rtf.format(Math.round(diff / 60), "minute");
  if (abs < 86_400) return rtf.format(Math.round(diff / 3600), "hour");
  if (abs < 30 * 86_400) return rtf.format(Math.round(diff / 86_400), "day");
  return rtf.format(Math.round(diff / (30 * 86_400)), "month");
}

/** "8080→80", or just "6379" when the port is not published. */
export function formatPort(p: PortMapping): string {
  const suffix = p.protocol && p.protocol !== "tcp" ? `/${p.protocol}` : "";
  if (p.publicPort == null) return `${p.privatePort}${suffix}`;
  if (p.publicPort === p.privatePort) return `${p.publicPort}${suffix}`;
  return `${p.publicPort}→${p.privatePort}${suffix}`;
}

import type { ContainerSummary, PortForward } from "../api/types";

export function localAddress(f: PortForward): string {
  // Not `localhost`: that may be ::1 first, where another program can listen.
  return `127.0.0.1:${f.localPort}`;
}

export function targetText(target: PortForward["target"]): string {
  if (target.kind === "container") return `${target.name}:${target.port}`;
  return target.host.includes(":") ? `[${target.host}]:${target.port}` : `${target.host}:${target.port}`;
}

export function parsePort(text: string): number | null {
  const s = text.trim();
  if (!/^\d{1,5}$/.test(s)) return null;
  const n = Number(s);
  return n >= 1 && n <= 65535 ? n : null;
}

/** The TCP ports a container exposes, inside it: only TCP can be forwarded. */
export function tcpPorts(c: ContainerSummary | undefined): number[] {
  const ports = (c?.ports ?? []).filter((p) => p.protocol === "tcp").map((p) => p.privatePort);
  return [...new Set(ports)].sort((a, b) => a - b);
}

/** Same number as the target when possible; 80 → 8080, as low ones need admin rights. */
export function suggestLocalPort(target: number, others: PortForward[]): number {
  const used = new Set(others.map((f) => f.localPort));
  let port = target < 1024 ? target + 8000 : target;
  while (used.has(port) && port < 65535) port++;
  return port;
}

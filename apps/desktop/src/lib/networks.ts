import type { ContainerNetwork, ContainerSummary, NetworkSummary } from "../api/types";

/** Network name or id (same as nem-core `is_valid_network_ref`). */
export function isValidNetworkName(s: string): boolean {
  return /^[A-Za-z0-9][A-Za-z0-9_.-]{0,254}$/.test(s);
}

/** A DNS alias for a container on a network. */
export function isValidAlias(s: string): boolean {
  return /^[A-Za-z0-9][A-Za-z0-9_.-]{0,62}$/.test(s);
}

interface Ip {
  v6: boolean;
  value: bigint;
}

function parseIpv4(s: string): Ip | null {
  const parts = s.split(".");
  if (parts.length !== 4) return null;
  let value = 0n;
  for (const p of parts) {
    if (!/^\d{1,3}$/.test(p) || Number(p) > 255 || (p.length > 1 && p.startsWith("0"))) return null;
    value = (value << 8n) | BigInt(Number(p));
  }
  return { v6: false, value };
}

function parseIpv6(s: string): Ip | null {
  if (!/^[0-9a-fA-F:]+$/.test(s) || s.split("::").length > 2) return null;
  const [head, tail] = s.includes("::") ? s.split("::") : [s, null];
  const groups = (x: string) => (x === "" ? [] : x.split(":"));
  const h = groups(head);
  const t = tail == null ? [] : groups(tail);
  const missing = 8 - h.length - t.length;
  if (tail == null ? missing !== 0 : missing < 1) return null;
  const all = [...h, ...Array<string>(tail == null ? 0 : missing).fill("0"), ...t];
  let value = 0n;
  for (const g of all) {
    if (!/^[0-9a-fA-F]{1,4}$/.test(g)) return null;
    value = (value << 16n) | BigInt(parseInt(g, 16));
  }
  return { v6: true, value };
}

export function parseIp(s: string): Ip | null {
  return s.includes(":") ? parseIpv6(s) : parseIpv4(s);
}

export interface Cidr {
  ip: Ip;
  prefix: number;
}

export function parseCidr(s: string): Cidr | null {
  const m = /^([^/]+)\/(\d{1,3})$/.exec(s);
  if (!m) return null;
  const ip = parseIp(m[1]);
  const prefix = Number(m[2]);
  if (!ip || prefix > (ip.v6 ? 128 : 32)) return null;
  return { ip, prefix };
}

function mask(v6: boolean, prefix: number): bigint {
  const bits = v6 ? 128n : 32n;
  const all = (1n << bits) - 1n;
  return (all << (bits - BigInt(prefix))) & all;
}

export function cidrContains(net: Cidr, ip: Ip): boolean {
  if (net.ip.v6 !== ip.v6) return false;
  const m = mask(ip.v6, net.prefix);
  return (net.ip.value & m) === (ip.value & m);
}

/** `10.0.0.0/24`, not an address inside a block (`10.0.0.5/24`). */
export function isBlockStart(c: Cidr): boolean {
  return (c.ip.value & ~mask(c.ip.v6, c.prefix)) === 0n;
}

/** Running, paused or between restarts: holds an endpoint on its networks. */
export const ACTIVE_STATES = new Set(["running", "paused", "restarting"]);

export interface NetworkUser {
  container: ContainerSummary;
  link: ContainerNetwork;
}

/** Whether a container's network entry is network `n`. */
export function linksTo(link: ContainerNetwork, n: Pick<NetworkSummary, "id" | "name">): boolean {
  return link.networkId ? link.networkId === n.id : link.name === n.name;
}

/** Containers per network id, and how many of them hold it (running). */
export function usersByNetwork(
  containers: ContainerSummary[] | undefined,
  networks: Pick<NetworkSummary, "id" | "name">[] | undefined,
) {
  const map = new Map<string, { all: NetworkUser[]; active: number }>();
  for (const n of networks ?? []) {
    const entry = { all: [] as NetworkUser[], active: 0 };
    for (const c of containers ?? []) {
      const link = (c.networks ?? []).find((l) => linksTo(l, n));
      if (!link) continue;
      entry.all.push({ container: c, link });
      if (ACTIVE_STATES.has(c.state)) entry.active++;
    }
    map.set(n.id, entry);
  }
  return map;
}

/** `172.20.0.0/16`, or what is known of the pools. */
export function subnetsOf(n: NetworkSummary): string[] {
  return n.pools.map((p) => p.subnet).filter((s): s is string => !!s);
}

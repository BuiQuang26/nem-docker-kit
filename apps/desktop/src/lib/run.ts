// Parsing for the Run container form. Same rules as `ContainerRun::validate`
// in nem-core.

import type { PortPublish } from "../api/types";
import { parseIp } from "./networks";

const PORT = /^\d{1,5}$/;

/** 1–65535, or null. */
export function parsePort(s: string): number | null {
  const n = PORT.test(s) ? Number(s) : 0;
  return n >= 1 && n <= 65535 ? n : null;
}

/** `8080`, `127.0.0.1:8080`, `[::1]:8080`, or empty for a free port. */
export function parseHostPort(s: string): Pick<PortPublish, "hostIp" | "hostPort"> | null {
  if (!s) return { hostIp: null, hostPort: null };
  const i = s.lastIndexOf(":");
  const hostPort = parsePort(s.slice(i + 1));
  if (hostPort == null) return null;
  if (i < 0) return { hostIp: null, hostPort };
  const raw = s.slice(0, i);
  const bracketed = /^\[(.+)\]$/.exec(raw);
  const ip = parseIp(bracketed ? bracketed[1] : raw);
  if (!ip || ip.v6 !== (bracketed != null)) return null;
  return { hostIp: bracketed ? bracketed[1] : raw, hostPort };
}

/** Same rule as nem-core `is_valid_container_name`. */
export function isValidContainerName(s: string): boolean {
  return /^[A-Za-z0-9][A-Za-z0-9_.-]{1,127}$/.test(s);
}

/** Absolute, without `.`, `..` or empty parts. */
export function isCleanPath(s: string): boolean {
  if (s === "/") return true;
  return (
    s.startsWith("/") &&
    // eslint-disable-next-line no-control-regex
    !/[\u0000-\u001f\u007f-\u009f]/.test(s) &&
    s
      .slice(1)
      .split("/")
      .every((p) => p !== "" && p !== "." && p !== "..")
  );
}

/**
 * `KEY=value` per line, blank lines and `#` comments skipped. The value is
 * kept as typed. Returns the 1-based number of the first bad line instead.
 */
export function parseEnv(text: string): { values: string[] } | { badLine: number } {
  const values: string[] = [];
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trimStart();
    if (!line || line.startsWith("#")) continue;
    if (!/^[^\s=]+=/.test(line)) return { badLine: i + 1 };
    values.push(line);
  }
  return { values };
}

/**
 * Splits a command line into arguments like a shell does with quotes and
 * backslashes, without expanding anything. null: a quote is not closed.
 */
export function splitCommand(text: string): string[] | null {
  const out: string[] = [];
  let word: string | null = null;
  let quote: string | null = null;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    const next = text[i + 1];
    if (quote) {
      if (ch === quote) quote = null;
      else if (ch === "\\" && quote === '"' && next != null && '"\\$`'.includes(next)) {
        word += next;
        i++;
      } else word += ch;
    } else if (ch === "'" || ch === '"') {
      quote = ch;
      word ??= "";
    } else if (ch === "\\" && next != null) {
      word = (word ?? "") + next;
      i++;
    } else if (/\s/.test(ch)) {
      if (word != null) out.push(word);
      word = null;
    } else word = (word ?? "") + ch;
  }
  if (quote) return null;
  if (word != null) out.push(word);
  return out;
}

const UNITS: Record<string, number> = { "": 1024 ** 2, k: 1024, m: 1024 ** 2, g: 1024 ** 3 };

/** `512m`, `1.5g`, or a number of MB. null: not a size, or below 6 MB. */
export function parseMemory(s: string): number | null {
  const m = /^(\d+(?:\.\d+)?)\s*([kmg]?)(?:i?b)?$/i.exec(s);
  if (!m) return null;
  const bytes = Math.round(Number(m[1]) * UNITS[m[2].toLowerCase()]);
  return bytes >= 6 * 1024 ** 2 && Number.isSafeInteger(bytes) ? bytes : null;
}

export function parseCpus(s: string): number | null {
  const n = /^\d*\.?\d+$/.test(s) ? Number(s) : 0;
  return n >= 0.01 && n <= 4096 ? n : null;
}

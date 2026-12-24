// SSH and container terminals: src-tauri/src/terminal.rs. Output streams over a Tauri
// channel; outside the Tauri window a small echo shell stands in for it.

import { Channel, invoke } from "@tauri-apps/api/core";

import type { ServerId } from "./types";

/** Mirrors `terminal::MAX_PER_SERVER` on the backend. */
export const MAX_TERMINALS_PER_SERVER = 4;

export type TerminalEvent =
  | { kind: "output"; data: string }
  | { kind: "exit"; code: number | null; signal: string | null }
  | { kind: "error"; message: string }
  | { kind: "closed" };

export interface ExecOptions {
  /** Shell name or path; bash, else sh, when not given. */
  shell?: string;
  /** `user[:group]`; the container's own user when not given. */
  user?: string;
}

/** Mirrors `nem_core::ExecTarget`. */
export interface ExecTarget extends ExecOptions {
  /** Container id. */
  container: string;
}

export interface TerminalApi {
  /** Opens an SSH shell, or a container's when `exec` is given; resolves to its id. Events may arrive before it resolves. */
  open(
    serverId: ServerId,
    exec: ExecTarget | null,
    cols: number,
    rows: number,
    onEvent: (event: TerminalEvent) => void,
  ): Promise<string>;
  input(id: string, data: string): Promise<void>;
  resize(id: string, cols: number, rows: number): Promise<void>;
  close(id: string): Promise<void>;
}

const tauriTerminal: TerminalApi = {
  open(serverId, exec, cols, rows, onEvent) {
    const channel = new Channel<TerminalEvent>();
    channel.onmessage = onEvent;
    return invoke<string>("open_terminal", {
      serverId,
      exec,
      cols,
      rows,
      onEvent: channel,
    });
  },
  input: (terminalId, data) => invoke("terminal_input", { terminalId, data }),
  resize: (terminalId, cols, rows) => invoke("terminal_resize", { terminalId, cols, rows }),
  close: (terminalId) => invoke("close_terminal", { terminalId }),
};

// ----- browser preview (`npm run dev` without Tauri) -----

const PROMPT = "\x1b[32mdemo@preview\x1b[0m:\x1b[34m~\x1b[0m$ ";

interface MockSession {
  prompt: string;
  line: string;
  emit: (event: TerminalEvent) => void;
}

const sessions = new Map<string, MockSession>();
let nextId = 0;

function end(id: string, s: MockSession) {
  sessions.delete(id);
  s.emit({ kind: "exit", code: 0, signal: null });
  s.emit({ kind: "closed" });
}

const mockTerminal: TerminalApi = {
  async open(_serverId, exec, _cols, _rows, onEvent) {
    const id = `mock-${++nextId}`;
    const prompt = exec
      ? `${exec.user ?? "root"}@${exec.container.slice(0, 12)}:/${exec.user ? "$" : "#"} `
      : PROMPT;
    sessions.set(id, { prompt, line: "", emit: onEvent });
    setTimeout(
      () =>
        onEvent({
          kind: "output",
          data: `Browser preview: no SSH here, this shell only echoes.\r\n\r\n${prompt}`,
        }),
      150,
    );
    return id;
  },
  async input(id, data) {
    const s = sessions.get(id);
    if (!s) throw { code: "terminalClosed", message: `terminal ${id} is closed` };
    let out = "";
    for (const c of data) {
      if (c === "\r") {
        const cmd = s.line.trim();
        s.line = "";
        if (cmd === "exit") {
          s.emit({ kind: "output", data: out + "\r\nlogout\r\n" });
          return end(id, s);
        }
        out += "\r\n" + (cmd ? `${cmd}: not available in the browser preview\r\n` : "") + s.prompt;
      } else if (c === "\x7f") {
        if (s.line) {
          s.line = s.line.slice(0, -1);
          out += "\b \b";
        }
      } else if (c === "\x03") {
        s.line = "";
        out += "^C\r\n" + s.prompt;
      } else if (c >= " ") {
        s.line += c;
        out += c;
      }
    }
    if (out) s.emit({ kind: "output", data: out });
  },
  async resize() {},
  async close(id) {
    const s = sessions.get(id);
    if (s) {
      sessions.delete(id);
      s.emit({ kind: "closed" });
    }
  },
};

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const terminalApi: TerminalApi = inTauri ? tauriTerminal : mockTerminal;

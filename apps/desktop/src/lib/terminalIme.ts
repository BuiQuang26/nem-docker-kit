import type { Terminal } from "@xterm/xterm";

const MODIFIER_KEYS = new Set([
  "Shift",
  "Control",
  "Alt",
  "Meta",
  "CapsLock",
  "AltGraph",
]);

/**
 * Returns true if `key` from a `keyCode === 0` event represents synthetic
 * Unicode text (e.g. EVKey/OpenKey `CGEventKeyboardSetUnicodeString`) rather
 * than a named DOM key (`Fn`, `F13`, `Unidentified`, `UIKeyInput*`, ...).
 */
export function isSyntheticTextKey(key: string): boolean {
  if (!key) return false;
  const chars = [...key];
  if (chars.length === 1) {
    return (chars[0].codePointAt(0) ?? 0) >= 0x20;
  }
  // Multi-codepoint text (NFD combining marks, emoji ZWJ) always has non-ASCII;
  // named DOM keys ("Fn", "F13", "AudioVolumeUp", "UIKeyInputUpArrow") are ASCII.
  return /[^\x00-\x7f]/.test(key);
}

/**
 * Computes the minimal Backspace + text sequence to transform `prev` into `next`.
 * Uses NFC code points so precomposed Vietnamese characters map 1-to-1 with Backspace.
 */
export function diffImeText(prev: string, next: string): string {
  const a = [...prev.normalize("NFC")];
  const b = [...next.normalize("NFC")];
  let prefix = 0;
  while (prefix < a.length && prefix < b.length && a[prefix] === b[prefix]) {
    prefix++;
  }
  const deletes = a.length - prefix;
  const inserts = b.slice(prefix).join("");
  return "\x7f".repeat(deletes) + inserts;
}

/**
 * Fixes Vietnamese and CJK IME input in xterm.js on macOS WKWebView (Tauri / Safari):
 *
 * 1. macOS built-in Vietnamese Telex / VNI composition (`compositionstart/update/end`):
 *    xterm's built-in `CompositionHelper` ignores `compositionend.data` and slices
 *    `textarea.value` inside `setTimeout(0)`, which drops committed words when Space
 *    or Enter arrives on the same tick. We handle composition synchronously in capture
 *    phase and render a cursor-aligned preview overlay.
 * 2. macOS in-place diacritic replacement (`keyCode === 229` + `insertReplacementText` /
 *    `insertText` without `compositionstart`): we diff `textarea.value` and emit the
 *    exact Backspaces + replacement text so Telex/VNI tone changes work live.
 * 3. Third-party macOS IMEs (EVKey, OpenKey) injecting synthetic Unicode via
 *    `CGEventKeyboardSetUnicodeString`: WebKit delivers `keyCode === 0` + `input(insertText)`
 *    with `composed: true`, which xterm's `_keyDown` and `_inputEvent` both ignore.
 */
export function installMacImeBridge(host: HTMLElement, term: Terminal): () => void {
  const textarea = term.textarea;
  if (!textarea) return () => {};

  const overlay = document.createElement("div");
  overlay.className = "terminal-ime";
  overlay.hidden = true;
  host.appendChild(overlay);

  let composing = false;
  let composingText = "";
  let ignoreNextCompositionEnd = false;
  let lastSynced = "";
  let justCommitted = "";
  let xtermHandledKey: string | null = null;
  let lastKeyDownWasIme = false;

  const keyDisposable = term.onKey(({ key, domEvent }) => {
    if (domEvent.type === "keydown" || domEvent.type === "keypress") {
      xtermHandledKey = key;
    }
  });

  const resetBuffer = () => {
    lastSynced = "";
    if (textarea.value !== "") textarea.value = "";
  };

  const cancelComposition = (refocus: boolean) => {
    ignoreNextCompositionEnd = true;
    composing = false;
    composingText = "";
    positionOverlay("");
    resetBuffer();
    if (refocus) {
      textarea.blur();
      textarea.focus({ preventScroll: true });
    }
    window.queueMicrotask(() => {
      ignoreNextCompositionEnd = false;
    });
  };

  const positionOverlay = (text: string) => {
    if (!text) {
      overlay.hidden = true;
      overlay.textContent = "";
      return;
    }
    const screen = host.querySelector<HTMLElement>(".xterm-screen");
    if (screen && screen.clientWidth > 0 && screen.clientHeight > 0) {
      const hostRect = host.getBoundingClientRect();
      const screenRect = screen.getBoundingClientRect();
      const cellW = screen.clientWidth / Math.max(1, term.cols);
      const cellH = screen.clientHeight / Math.max(1, term.rows);
      const x = Math.min(term.buffer.active.cursorX, Math.max(0, term.cols - 1)) * cellW;
      const y = term.buffer.active.cursorY * cellH;
      const left = screenRect.left - hostRect.left + x;
      const top = screenRect.top - hostRect.top + y;
      overlay.style.left = `${left}px`;
      overlay.style.top = `${top}px`;
      overlay.style.maxWidth = `${Math.max(cellW * 4, hostRect.width - left)}px`;
      overlay.style.height = `${cellH}px`;
      overlay.style.lineHeight = `${cellH}px`;
      overlay.style.fontSize = `${term.options.fontSize ?? 13}px`;
      // Keep the hidden textarea near the cursor so macOS IME candidate popups align.
      textarea.style.left = `${x}px`;
      textarea.style.top = `${y}px`;
    }
    overlay.textContent = text;
    overlay.hidden = false;
  };

  const onCompositionStart = (e: CompositionEvent) => {
    if (e.target !== textarea) return;
    e.stopPropagation();
    ignoreNextCompositionEnd = false;
    composing = true;
    composingText = (e.data ?? "").normalize("NFC");
    xtermHandledKey = null;
    positionOverlay(composingText);
  };

  const onCompositionUpdate = (e: CompositionEvent) => {
    if (e.target !== textarea) return;
    e.stopPropagation();
    composing = true;
    composingText = (e.data ?? "").normalize("NFC");
    positionOverlay(composingText);
  };

  const onCompositionEnd = (e: CompositionEvent) => {
    if (e.target !== textarea) return;
    e.stopPropagation();
    composing = false;
    composingText = "";
    positionOverlay("");

    if (ignoreNextCompositionEnd) {
      ignoreNextCompositionEnd = false;
      resetBuffer();
      return;
    }

    const committed = (e.data ?? "").normalize("NFC");
    if (committed) {
      term.input(committed, true);
      justCommitted = committed;
    }
    // Sync baseline to WebKit's current textarea content so any synchronous
    // post-composition `input` event (e.g. a trailing space) only diffs new chars.
    lastSynced = textarea.value.normalize("NFC");
    // Clear after WebKit finishes any synchronous trailing `input` event.
    window.queueMicrotask(() => {
      justCommitted = "";
      if (!composing) resetBuffer();
    });
  };

  const onKeyPress = (e: KeyboardEvent) => {
    if (e.target !== textarea) return;
    if (composing || e.isComposing || lastKeyDownWasIme || xtermHandledKey !== null) {
      e.stopPropagation();
    }
  };

  const onKeyUp = (e: KeyboardEvent) => {
    if (e.target !== textarea || xtermHandledKey === null) return;
    if (
      e.key === xtermHandledKey ||
      (e.key === "Enter" && xtermHandledKey === "\r") ||
      (e.key === "Backspace" && xtermHandledKey === "\x7f")
    ) {
      xtermHandledKey = null;
    }
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.target !== textarea) return;
    justCommitted = "";
    xtermHandledKey = null;
    lastKeyDownWasIme = false;

    const isCopyShortcut = e.metaKey && !e.ctrlKey && !e.altKey && e.key.toLowerCase() === "c";

    // Guard against stale `textarea.value` left by xterm's right-click selection
    // handler leaking into an upcoming IME diff.
    if (!composing && lastSynced === "" && textarea.value !== "" && !isCopyShortcut) {
      textarea.value = "";
    }

    // Never block app/shell modifier shortcuts (Ctrl+C, Cmd+K, Ctrl+`, Cmd+V, ...).
    if (e.metaKey || e.ctrlKey) {
      if (!MODIFIER_KEYS.has(e.key) && !isCopyShortcut) {
        if (composing) {
          cancelComposition(false);
        } else {
          resetBuffer();
        }
      }
      return;
    }

    // Tab during composition (e.g. `cd doc` + Tab with macOS Vietnamese Telex):
    // prevent focus from leaving the terminal, commit the preedit, and send Tab.
    if (composing && e.key === "Tab") {
      e.preventDefault();
      e.stopPropagation();
      const pending = composingText || textarea.value.normalize("NFC");
      cancelComposition(true);
      term.input(pending + (e.shiftKey ? "\x1b[Z" : "\t"), true);
      return;
    }

    // Active IME composition or VK_PROCESSKEY (229): stop xterm from interfering,
    // but let WebKit's native IME handle the keystroke untouched.
    if (composing || e.isComposing || e.keyCode === 229) {
      lastKeyDownWasIme = true;
      e.stopPropagation();
      return;
    }

    // Synthetic Unicode injection (EVKey / OpenKey via CGEventKeyboardSetUnicodeString).
    if (e.keyCode === 0 && !e.altKey) {
      if (isSyntheticTextKey(e.key)) {
        e.preventDefault();
        e.stopPropagation();
        resetBuffer();
        term.input(e.key.normalize("NFC"), true);
        return;
      }
      if (e.key === "Unidentified") {
        // Let WebKit emit `input(insertText)` for onInput without xterm interfering.
        lastKeyDownWasIme = true;
        e.stopPropagation();
        return;
      }
      // Other keyCode === 0 keys (e.g. UIKeyInputUpArrow, Fn, F13): let xterm decide.
      return;
    }

    // Bare modifier keys (Shift, Alt, CapsLock) do not edit text: keep shadow buffer.
    if (MODIFIER_KEYS.has(e.key)) {
      return;
    }

    // Normal key handled by xterm: keep our shadow buffer in sync for Backspace,
    // and clear on word boundaries / control keys.
    if (e.key === "Backspace" && lastSynced.length > 0) {
      const chars = [...lastSynced];
      chars.pop();
      lastSynced = chars.join("");
      textarea.value = lastSynced;
    } else if (lastSynced.length > 0) {
      resetBuffer();
    }
  };

  const onInput = (e: Event) => {
    if (e.target !== textarea) return;

    if (composing) {
      e.stopPropagation();
      return;
    }

    const ie = e as InputEvent;
    const type = ie.inputType ?? "";
    // Let xterm handle clipboard pastes via its native `paste` listener.
    if (type === "insertFromPaste" || type === "insertFromDrop") {
      xtermHandledKey = null;
      resetBuffer();
      return;
    }

    // macOS Telex/VNI commits a word on Enter and then inserts a newline into the
    // textarea; forward `\r` so commands execute on the first Enter press.
    if (type === "insertLineBreak") {
      e.stopPropagation();
      if (xtermHandledKey === "\r") {
        xtermHandledKey = null;
      } else {
        term.input("\r", true);
      }
      resetBuffer();
      return;
    }

    if (
      type &&
      type !== "insertText" &&
      type !== "insertReplacementText" &&
      type !== "deleteContentBackward" &&
      type !== "deleteContentForward"
    ) {
      return;
    }

    e.stopPropagation();

    const data = ie.data ? ie.data.normalize("NFC") : "";
    const nextValue = textarea.value.normalize("NFC");

    // xterm's `_keyDown` or `_keyPress` already handled this keystroke; skip the
    // trailing `input` event so characters are never sent twice.
    if (
      xtermHandledKey !== null &&
      ((type === "deleteContentBackward" && xtermHandledKey === "\x7f") ||
        (data !== "" && data === xtermHandledKey) ||
        (nextValue !== "" && nextValue === xtermHandledKey))
    ) {
      xtermHandledKey = null;
      resetBuffer();
      return;
    }
    xtermHandledKey = null;

    if (justCommitted && data && (data === justCommitted || justCommitted.endsWith(data))) {
      justCommitted = "";
      resetBuffer();
      return;
    }

    if (nextValue === lastSynced && data) {
      // Fallback when WebKit reports `ie.data` without updating `textarea.value`.
      term.input(data, true);
      resetBuffer();
      return;
    }

    const payload = diffImeText(lastSynced, nextValue);
    if (payload) {
      term.input(payload, true);
    }

    if (!nextValue || /\s$/.test(nextValue) || nextValue.length > 48) {
      resetBuffer();
    } else {
      lastSynced = nextValue;
    }
  };

  const onCopy = () => {
    window.queueMicrotask(() => {
      if (!composing && lastSynced === "" && textarea.value !== "") {
        textarea.value = "";
      }
    });
  };

  const onBlur = () => {
    composing = false;
    composingText = "";
    xtermHandledKey = null;
    lastKeyDownWasIme = false;
    positionOverlay("");
    resetBuffer();
  };

  host.addEventListener("compositionstart", onCompositionStart, true);
  host.addEventListener("compositionupdate", onCompositionUpdate, true);
  host.addEventListener("compositionend", onCompositionEnd, true);
  host.addEventListener("keydown", onKeyDown, true);
  host.addEventListener("keypress", onKeyPress, true);
  host.addEventListener("keyup", onKeyUp, true);
  host.addEventListener("input", onInput, true);
  textarea.addEventListener("copy", onCopy);
  textarea.addEventListener("blur", onBlur);

  return () => {
    keyDisposable.dispose();
    host.removeEventListener("compositionstart", onCompositionStart, true);
    host.removeEventListener("compositionupdate", onCompositionUpdate, true);
    host.removeEventListener("compositionend", onCompositionEnd, true);
    host.removeEventListener("keydown", onKeyDown, true);
    host.removeEventListener("keypress", onKeyPress, true);
    host.removeEventListener("keyup", onKeyUp, true);
    host.removeEventListener("input", onInput, true);
    textarea.removeEventListener("copy", onCopy);
    textarea.removeEventListener("blur", onBlur);
    overlay.remove();
  };
}

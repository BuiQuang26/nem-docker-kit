import { useMutation, useQuery } from "@tanstack/react-query";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type {
  AuthMethod,
  CommandError,
  ProbeReport,
  ServerInput,
  ServerProfile,
  SshConfigHost,
  TransportPreference,
} from "../api/types";
import { Icon } from "./Icon";
import { ModalDialog } from "./Modal";
import { Select } from "./Select";

type AuthKind = AuthMethod["kind"];

interface Form {
  name: string;
  group: string;
  host: string;
  port: string;
  user: string;
  authKind: AuthKind;
  agentFingerprint: string | null;
  keyPath: string;
  secret: string;
  saveSecret: boolean;
  proxyJump: string;
  transport: TransportPreference;
  dockerSocket: string;
  production: boolean;
  allowSudo: boolean;
}

const EMPTY: Form = {
  name: "",
  group: "",
  host: "",
  port: "22",
  user: "",
  authKind: "agent",
  agentFingerprint: null,
  keyPath: "~/.ssh/id_ed25519",
  secret: "",
  saveSecret: true,
  proxyJump: "",
  transport: "auto",
  dockerSocket: "/var/run/docker.sock",
  production: false,
  allowSudo: false,
};

function fromProfile(p: ServerProfile): Form {
  return {
    ...EMPTY,
    name: p.name,
    group: p.group,
    host: p.host,
    port: String(p.port),
    user: p.user,
    authKind: p.auth.kind,
    agentFingerprint: p.auth.kind === "agent" ? p.auth.fingerprint : null,
    keyPath: p.auth.kind === "keyFile" ? p.auth.path : EMPTY.keyPath,
    proxyJump: p.proxyJump ?? "",
    transport: p.transport,
    dockerSocket: p.dockerSocket,
    production: p.production,
    allowSudo: p.allowSudo,
  };
}

/** Fields that change what a connection test would see (never embeds plaintext secret). */
const endpointKey = (f: Form, secretRev: number) =>
  JSON.stringify([
    f.host.trim(),
    f.port,
    f.user.trim(),
    f.authKind,
    f.agentFingerprint,
    f.keyPath,
    secretRev,
    f.proxyJump,
    f.transport,
    f.dockerSocket,
  ]);

interface Props {
  /** Edit this server; absent = add a new one. */
  editing?: ServerProfile;
  groups: string[];
  onClose: () => void;
  /** Saved (and asked to connect). */
  onSaved: (profile: ServerProfile) => void;
  onDeleted: (id: string) => void;
}

export function ServerDialog({ editing, groups, onClose, onSaved, onDeleted }: Props) {
  const { t } = useTranslation();
  const uid = useId();
  const importWrap = useRef<HTMLDivElement>(null);
  const importBtn = useRef<HTMLButtonElement>(null);
  const [form, setForm] = useState<Form>(() => (editing ? fromProfile(editing) : EMPTY));
  const [secretRev, setSecretRev] = useState(0);
  const [clearSecret, setClearSecret] = useState(false);
  const saveSecretTouched = useRef(false);
  const [report, setReport] = useState<{ key: string; report: ProbeReport } | null>(null);
  const [trusted, setTrusted] = useState<string | null>(null);
  const [fieldError, setFieldError] = useState<{ field: string; message: string } | null>(null);
  const [probing, setProbing] = useState(false);
  const [probeError, setProbeError] = useState<CommandError | null>(null);
  const probeGen = useRef(0);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [importOpen, setImportOpen] = useState(false);
  const [showSecret, setShowSecret] = useState(false);

  useEffect(() => () => {
    probeGen.current++;
  }, []);

  useEffect(() => {
    if (!importOpen) return;
    const onDown = (e: MouseEvent) => {
      if (!importWrap.current?.contains(e.target as Node)) setImportOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [importOpen]);

  const set = <K extends keyof Form>(key: K, value: Form[K]) => {
    if (key === "saveSecret") saveSecretTouched.current = true;
    if (key === "secret") {
      setSecretRev((n) => n + 1);
      if (value) setClearSecret(false);
    }
    if (key === "authKind") {
      setClearSecret(false);
    }
    setForm((f) => {
      const next = { ...f, [key]: value };
      // Trust applies to one host:port only.
      if ((key === "host" || key === "port") && value !== f[key]) setTrusted(null);
      return next;
    });
    if (fieldError?.field === key || (key === "keyPath" && fieldError?.field === "keyPath")) setFieldError(null);
  };

  const secretStatus = useQuery({
    queryKey: ["secretStatus", editing?.id ?? null],
    queryFn: () => api.serverSecretStatus(editing?.id ?? null),
  });

  // Preserve session-only vs keychain preference when opening Edit, and reflect
  // platforms without a native keychain so saving never silently upgrades RAM -> keychain.
  useEffect(() => {
    const st = secretStatus.data;
    if (!st || saveSecretTouched.current) return;
    if (!st.keychainAvailable) {
      setForm((f) => (f.saveSecret ? { ...f, saveSecret: false } : f));
    } else if (editing && (st.password || st.passphrase)) {
      setForm((f) => (f.saveSecret === st.savedInKeychain ? f : { ...f, saveSecret: st.savedInKeychain }));
    }
  }, [editing, secretStatus.data]);
  const agentKeys = useQuery({
    queryKey: ["agentKeys"],
    queryFn: api.listAgentKeys,
    enabled: form.authKind === "agent",
    retry: false,
  });
  const sshHosts = useQuery({
    queryKey: ["sshConfig"],
    queryFn: api.importSshConfig,
    enabled: importOpen,
    retry: false,
  });

  const input = (): ServerInput => {
    const auth: AuthMethod =
      form.authKind === "agent"
        ? { kind: "agent", fingerprint: form.agentFingerprint }
        : form.authKind === "keyFile"
          ? { kind: "keyFile", path: form.keyPath }
          : { kind: "password" };
    const port = Number(form.port);
    return {
      id: editing?.id ?? null,
      name: form.name,
      group: form.group,
      host: form.host,
      port: Number.isInteger(port) && port > 0 && port < 65536 ? port : 0,
      user: form.user,
      auth,
      proxyJump: form.proxyJump || null,
      transport: form.transport,
      dockerSocket: form.dockerSocket,
      production: form.production,
      allowSudo: form.allowSudo,
      secret: form.authKind === "agent" ? null : form.secret || null,
      saveSecret: keychainAvailable && form.saveSecret,
      clearSecret: form.authKind === "keyFile" && clearSecret && !form.secret,
      trustedHostKey: trusted,
    };
  };

  const onError = (e: unknown) => {
    const err = e as CommandError;
    if (err.code === "invalid" && err.field) setFieldError({ field: err.field, message: err.message });
  };

  // The report is only valid for the form values it was run with.
  // Tracked by generation counter so the user can cancel or close mid-test.
  const runProbe = async (i: ServerInput): Promise<ProbeReport | null> => {
    const gen = ++probeGen.current;
    const key = endpointKey(form, secretRev);
    setProbing(true);
    setProbeError(null);
    try {
      const r = await api.testConnection(i);
      if (probeGen.current !== gen) return null;
      setReport({ key, report: r });
      return r;
    } catch (e) {
      if (probeGen.current !== gen) return null;
      const err = e as CommandError;
      if (err.code === "invalid" && err.field) {
        setFieldError({ field: err.field, message: err.message });
      } else {
        setProbeError(err);
      }
      return null;
    } finally {
      if (probeGen.current === gen) setProbing(false);
    }
  };

  const cancelTest = () => {
    probeGen.current++;
    setProbing(false);
  };

  const handleClose = () => {
    probeGen.current++;
    onClose();
  };

  const save = useMutation({
    mutationFn: () => api.saveServer(input()),
    onSuccess: onSaved,
    onError,
  });

  const remove = useMutation({
    mutationFn: () => api.deleteServer(editing!.id),
    onSuccess: () => onDeleted(editing!.id),
  });

  const fresh = report && report.key === endpointKey(form, secretRev) ? report.report : null;
  const seenKey = fresh?.hostKey?.fingerprint ?? null;
  const keyStatus = fresh?.hostKeyStatus ?? null;
  const isTrusted = keyStatus === "trusted" || (seenKey != null && trusted === seenKey);
  // A key was seen and the user has not accepted it yet: saving waits.
  const needsTrust = seenKey != null && !isTrusted;

  const runTest = () => {
    setFieldError(null);
    void runProbe(input());
  };

  const trust = () => {
    if (!seenKey) return;
    setTrusted(seenKey);
    // Password login stopped before sending the password: run it again now.
    if (form.authKind === "password" || keyStatus === "changed") {
      void runProbe({ ...input(), trustedHostKey: seenKey });
    }
  };

  const onSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setFieldError(null);
    const editingSameEndpoint =
      editing && editing.host === form.host.trim() && String(editing.port) === form.port.trim();
    if (!editingSameEndpoint && !trusted && !fresh) {
      // Test first, so the user sees the host key before it is saved.
      const r = await runProbe(input());
      if (!r || r.hostKey) return; // show the key (or error) and wait
    }
    if (needsTrust) return;
    save.mutate();
  };

  const applyImport = (h: SshConfigHost) => {
    setForm((f) => ({
      ...f,
      name: f.name || h.alias,
      host: h.hostName ?? h.alias,
      port: String(h.port ?? 22),
      user: h.user ?? f.user,
      proxyJump: h.proxyJump ?? "",
      ...(h.identityFile ? { authKind: "keyFile" as const, keyPath: h.identityFile } : {}),
    }));
    setTrusted(null);
    setImportOpen(false);
  };

  const err = (field: string) =>
    fieldError?.field === field ? (
      <span className="field-error" id={`${uid}-${field}-err`} role="alert">
        {t(`serverForm.invalid.${field}`, { defaultValue: fieldError.message })}
      </span>
    ) : null;
  const invalid = (field: string) =>
    fieldError?.field === field
      ? { "aria-invalid": true, "aria-describedby": `${uid}-${field}-err` }
      : {};

  const keychainAvailable = secretStatus.data?.keychainAvailable ?? true;
  const savedInKeychain = secretStatus.data?.savedInKeychain ?? false;
  const savedSecret =
    form.authKind === "password"
      ? secretStatus.data?.password
      : form.authKind === "keyFile"
        ? secretStatus.data?.passphrase
        : false;
  const savedSecretPlaceholder = savedInKeychain
    ? t("serverForm.savedSecret")
    : t("serverForm.savedSecretSession");
  const groupOptions = useMemo(
    () => [...new Set([...groups, "Production", "Staging", "Lab"])],
    [groups],
  );
  const saving = save.isPending;
  const otherError = [probeError, save.error, remove.error].find(
    (e) => e && (e as CommandError).code !== "invalid",
  ) as CommandError | undefined;

  const importControl = (
    <div
      ref={importWrap}
      className="import-wrap"
      onKeyDown={(e) => {
        if (!importOpen) return;
        // Esc closes the menu, not the whole dialog.
        if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          setImportOpen(false);
          importBtn.current?.focus();
          return;
        }
        if (e.key === "ArrowDown" || e.key === "ArrowUp") {
          const items = [...(importWrap.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]') ?? [])];
          if (items.length === 0) return;
          e.preventDefault();
          const i = items.indexOf(document.activeElement as HTMLButtonElement);
          const next = e.key === "ArrowDown" ? (i + 1) % items.length : (i - 1 + items.length) % items.length;
          items[next]?.focus();
        }
      }}
    >
      <button
        ref={importBtn}
        type="button"
        className="btn"
        aria-haspopup="menu"
        aria-expanded={importOpen}
        onClick={() => setImportOpen((o) => !o)}
      >
        {t("serverForm.import")}
      </button>
      {importOpen && (
        <div className="popover" role="menu">
          {sshHosts.isLoading && <p className="muted">{t("loading")}</p>}
          {sshHosts.error && <p className="muted">{(sshHosts.error as unknown as CommandError).message}</p>}
          {sshHosts.data?.length === 0 && <p className="muted">{t("serverForm.importEmpty")}</p>}
          {sshHosts.data?.map((h) => (
            <button key={h.alias} type="button" role="menuitem" onClick={() => applyImport(h)}>
              <span>{h.alias}</span>
              <span className="mono faint">
                {h.user ? `${h.user}@` : ""}
                {h.hostName ?? h.alias}
                {h.port ? `:${h.port}` : ""}
              </span>
            </button>
          ))}
        </div>
      )}
    </div>
  );

  const footer = (
    <>
      {editing &&
        (confirmDelete ? (
          <span className="confirm-delete">
            {t("serverForm.deleteConfirm", { name: editing.name })}
            <button type="button" className="btn btn-danger" onClick={() => remove.mutate()} disabled={remove.isPending}>
              {t("serverForm.delete")}
            </button>
            <button type="button" className="btn" onClick={() => setConfirmDelete(false)}>
              {t("serverForm.keep")}
            </button>
          </span>
        ) : (
          <button type="button" className="btn btn-ghost-danger" onClick={() => setConfirmDelete(true)}>
            {t("serverForm.delete")}
          </button>
        ))}
      <span className="spacer" />
      {needsTrust && <span className="faint foot-hint">{t("serverForm.trustFirst")}</span>}
      <button type="button" className="btn btn-lg" onClick={handleClose} disabled={saving}>
        {t("serverForm.cancel")}
      </button>
      <button type="submit" className="btn btn-primary btn-lg" disabled={saving || probing || needsTrust}>
        {save.isPending ? t("serverForm.saving") : t("serverForm.saveConnect")}
      </button>
    </>
  );

  return (
    <ModalDialog
      title={editing ? t("serverForm.editTitle") : t("serverForm.title")}
      size="lg"
      busy={saving}
      noValidate
      headExtra={importControl}
      onClose={handleClose}
      onSubmit={onSubmit}
      footer={footer}
    >
          <div className="grid-2">
            <label className="field">
              {t("serverForm.name")}
              <input value={form.name} onChange={(e) => set("name", e.target.value)} autoFocus {...invalid("name")} />
              {err("name")}
            </label>
            <label className="field">
              {t("serverForm.group")}
              <input list={`${uid}-groups`} value={form.group} onChange={(e) => set("group", e.target.value)} placeholder={t("serverForm.groupPlaceholder")} />
              <datalist id={`${uid}-groups`}>
                {groupOptions.map((g) => (
                  <option key={g} value={g} />
                ))}
              </datalist>
            </label>
          </div>
          <div className="grid-host">
            <label className="field">
              {t("serverForm.host")}
              <input className="mono" value={form.host} onChange={(e) => set("host", e.target.value)} placeholder="10.0.1.12" spellCheck={false} autoCapitalize="off" {...invalid("host")} />
              {err("host")}
            </label>
            <label className="field">
              {t("serverForm.port")}
              <input className="mono" inputMode="numeric" value={form.port} onChange={(e) => set("port", e.target.value.replace(/\D/g, ""))} {...invalid("port")} />
              {err("port")}
            </label>
            <label className="field">
              {t("serverForm.user")}
              <input className="mono" value={form.user} onChange={(e) => set("user", e.target.value)} placeholder="deploy" spellCheck={false} autoCapitalize="off" {...invalid("user")} />
              {err("user")}
            </label>
          </div>

          <fieldset className="auth">
            <legend>{t("serverForm.auth")}</legend>
            <div className="segmented" role="group" aria-label={t("serverForm.auth")}>
              {(["agent", "keyFile", "password"] as const).map((k) => (
                <button key={k} type="button" aria-pressed={form.authKind === k} onClick={() => set("authKind", k)}>
                  {t(`serverForm.authKind.${k}`)}
                </button>
              ))}
            </div>

            {form.authKind === "agent" && (
              <div className="panel">
                {agentKeys.isLoading && <p className="muted">{t("loading")}</p>}
                {agentKeys.error && (
                  <p className="warn-text">
                    {t("serverForm.agentUnavailable")}{" "}
                    <span className="mono faint">{(agentKeys.error as unknown as CommandError).message}</span>
                  </p>
                )}
                {agentKeys.data && (
                  <>
                    <p>
                      {t("serverForm.agentFound", { count: agentKeys.data.length })}{" "}
                      <span className="muted">{t("serverForm.agentHint")}</span>
                    </p>
                    <label className="radio">
                      <input type="radio" name={`${uid}-agent`} checked={form.agentFingerprint == null} onChange={() => set("agentFingerprint", null)} />
                      {t("serverForm.agentAny")}
                    </label>
                    {agentKeys.data.map((k) => (
                      <label key={k.fingerprint} className="radio mono">
                        <input type="radio" name={`${uid}-agent`} checked={form.agentFingerprint === k.fingerprint} onChange={() => set("agentFingerprint", k.fingerprint)} />
                        <span className="key-alg">{k.algorithm.replace(/^ssh-/, "").toUpperCase()}</span>
                        <span className="ellipsis" title={k.fingerprint}>{k.fingerprint}</span>
                        <span className="faint">{k.comment}</span>
                      </label>
                    ))}
                  </>
                )}
              </div>
            )}

            {form.authKind === "keyFile" && (
              <>
                <div className="grid-2">
                  <label className="field">
                    {t("serverForm.keyPath")}
                    <input className="mono" value={form.keyPath} onChange={(e) => set("keyPath", e.target.value)} spellCheck={false} {...invalid("keyPath")} />
                    {err("keyPath")}
                  </label>
                  <label className="field">
                    {t("serverForm.passphrase")}
                    <span className="secret-input">
                      <input
                        type={showSecret ? "text" : "password"}
                        value={form.secret}
                        onChange={(e) => set("secret", e.target.value)}
                        placeholder={
                          clearSecret
                            ? t("serverForm.passphraseCleared")
                            : savedSecret
                              ? savedSecretPlaceholder
                              : t("serverForm.optional")
                        }
                        autoComplete="off"
                      />
                      <button
                        type="button"
                        className="btn btn-icon secret-toggle"
                        aria-label={showSecret ? t("serverForm.hideSecret") : t("serverForm.showSecret")}
                        aria-pressed={showSecret}
                        onClick={() => setShowSecret((v) => !v)}
                      >
                        <Icon name={showSecret ? "eyeOff" : "eye"} size={15} />
                      </button>
                    </span>
                    {editing && savedSecret && !form.secret && (
                      <span className="secret-meta">
                        <button
                          type="button"
                          className="link-btn"
                          onClick={() => {
                            setClearSecret((v) => !v);
                            setSecretRev((n) => n + 1);
                          }}
                        >
                          {clearSecret ? t("serverForm.undoClear") : t("serverForm.clearPassphrase")}
                        </button>
                      </span>
                    )}
                  </label>
                </div>
                <label className="check">
                  <input
                    type="checkbox"
                    checked={keychainAvailable && form.saveSecret}
                    disabled={!keychainAvailable}
                    onChange={(e) => set("saveSecret", e.target.checked)}
                  />
                  {t("serverForm.savePassphrase")}
                </label>
                {!keychainAvailable && <span className="hint">{t("serverForm.keychainUnavailable")}</span>}
              </>
            )}

            {form.authKind === "password" && (
              <>
                <label className="field narrow">
                  {t("serverForm.password")}
                  <span className="secret-input">
                    <input
                      type={showSecret ? "text" : "password"}
                      value={form.secret}
                      onChange={(e) => set("secret", e.target.value)}
                      placeholder={savedSecret ? savedSecretPlaceholder : ""}
                      autoComplete="off"
                      {...invalid("secret")}
                    />
                    <button
                      type="button"
                      className="btn btn-icon secret-toggle"
                      aria-label={showSecret ? t("serverForm.hideSecret") : t("serverForm.showSecret")}
                      aria-pressed={showSecret}
                      onClick={() => setShowSecret((v) => !v)}
                    >
                      <Icon name={showSecret ? "eyeOff" : "eye"} size={15} />
                    </button>
                  </span>
                  {err("secret")}
                </label>
                <label className="check">
                  <input
                    type="checkbox"
                    checked={keychainAvailable && form.saveSecret}
                    disabled={!keychainAvailable}
                    onChange={(e) => set("saveSecret", e.target.checked)}
                  />
                  {t("serverForm.savePassword")}
                </label>
                {!keychainAvailable && <span className="hint">{t("serverForm.keychainUnavailable")}</span>}
              </>
            )}
          </fieldset>

          <details className="advanced" open={!!editing && (editing.proxyJump != null || editing.transport !== "auto")}>
            <summary>{t("serverForm.advanced")}</summary>
            <div className="grid-3">
              <label className="field">
                {t("serverForm.proxyJump")}
                <input className="mono" value={form.proxyJump} onChange={(e) => set("proxyJump", e.target.value)} placeholder="user@bastion:22" spellCheck={false} />
                {form.proxyJump && <span className="hint">{t("serverForm.proxyJumpSoon")}</span>}
              </label>
              <div className="field">
                <label htmlFor={`${uid}-transport`}>{t("serverForm.transport")}</label>
                <Select
                  id={`${uid}-transport`}
                  value={form.transport}
                  options={[
                    { value: "auto", label: t("serverForm.transports.auto") },
                    { value: "socketForward", label: t("serverForm.transports.socketForward") },
                    { value: "dialStdio", label: t("serverForm.transports.dialStdio") },
                    { value: "cli", label: t("serverForm.transports.cli"), disabled: true },
                  ]}
                  onChange={(v) => set("transport", v as TransportPreference)}
                />
              </div>
              <label className="field">
                {t("serverForm.dockerSocket")}
                <input className="mono" value={form.dockerSocket} onChange={(e) => set("dockerSocket", e.target.value)} spellCheck={false} {...invalid("dockerSocket")} />
                {err("dockerSocket")}
              </label>
            </div>
            <div className="checks">
              <label className="check">
                <input type="checkbox" checked={form.production} onChange={(e) => set("production", e.target.checked)} />
                {t("serverForm.production")}
              </label>
              <label className="check">
                <input type="checkbox" checked={form.allowSudo} onChange={(e) => set("allowSudo", e.target.checked)} />
                {t("serverForm.allowSudo")}
              </label>
            </div>
          </details>

          <section className="probe" aria-labelledby={`${uid}-probe`} aria-busy={probing}>
            <div className="probe-head">
              <h2 id={`${uid}-probe`}>{t("serverForm.test")}</h2>
              <div className="probe-actions">
                {probing ? (
                  <>
                    <span className="faint">{t("serverForm.testing")}</span>
                    <button type="button" className="btn" onClick={cancelTest}>
                      {t("serverForm.cancelTest")}
                    </button>
                  </>
                ) : (
                  <button type="button" className="btn btn-accent" onClick={runTest} disabled={saving}>
                    {fresh ? t("serverForm.rerun") : t("serverForm.runTest")}
                  </button>
                )}
              </div>
            </div>
            {!fresh && !probing && <p className="muted">{t("serverForm.testHint")}</p>}
            {report && !fresh && !probing && <p className="faint">{t("serverForm.testStale")}</p>}
            {fresh && (
              <ol className="steps">
                {fresh.steps
                  .filter((s) => s.status !== "skipped" || fresh.steps.some((x) => x.status === "failed" || x.status === "warn"))
                  .map((s) => (
                    <li key={s.id} className={`step step-${s.status}`}>
                      <span className="step-icon" aria-hidden="true">
                        {{ ok: "✓", warn: "!", failed: "✕", skipped: "–" }[s.status]}
                      </span>
                      <span className="sr-only">{t(`serverForm.stepStatus.${s.status}`)}:</span>
                      <span>
                        {t(`serverForm.steps.${s.id}`)}
                        {s.status === "skipped" && s.id === "auth" && keyStatus === "new" && form.authKind === "password" ? (
                          <span className="faint"> · {t("serverForm.waitingForTrust")}</span>
                        ) : (
                          s.detail && <span className={`detail mono ${s.status === "failed" ? "" : "faint"}`}> {s.detail}</span>
                        )}
                        {s.ms != null && <span className="faint"> · {s.ms} ms</span>}
                      </span>
                    </li>
                  ))}
              </ol>
            )}
            {fresh && seenKey && keyStatus === "new" && (
              <div className={`banner ${isTrusted ? "banner-ok" : "banner-warn"}`}>
                {isTrusted ? (
                  <span>
                    {t("serverForm.keyTrusted")} <span className="mono">{seenKey}</span>
                  </span>
                ) : (
                  <>
                    <span>
                      {form.authKind === "password" ? t("serverForm.keyNewPassword") : t("serverForm.keyNew")}{" "}
                      <span className="mono">{seenKey}</span>
                    </span>
                    <button type="button" className="btn btn-banner" onClick={trust}>
                      {t("serverForm.trustKey")}
                    </button>
                  </>
                )}
              </div>
            )}
            {fresh && seenKey && keyStatus === "changed" && !isTrusted && (
              <div className="banner banner-danger" role="alert">
                <span>
                  {t("serverForm.keyChanged")} <span className="mono">{seenKey}</span>
                </span>
                <button type="button" className="btn btn-banner" onClick={trust}>
                  {t("serverForm.replaceKey")}
                </button>
              </div>
            )}
          </section>

          {otherError && (
            <p className="form-error" role="alert">
              {t(`errors.${otherError.code}`, { defaultValue: t("errors.generic", { message: otherError.message }) })}
            </p>
          )}
    </ModalDialog>
  );
}

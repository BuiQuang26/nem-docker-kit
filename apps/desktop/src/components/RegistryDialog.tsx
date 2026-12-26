import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, RegistryLogin, ServerId } from "../api/types";
import { typedRegistry } from "../lib/images";
import { Icon } from "./Icon";
import { ModalDialog } from "./Modal";

interface Props {
  serverId: ServerId;
  /** Fixes the registry: the one that refused a pull. */
  initialRegistry?: string;
  onClose: () => void;
  /** Called after a login; without it the dialog stays open. */
  onLoggedIn?: () => void;
}

/** Shared with the Images toolbar, which shows how many there are. */
export function useRegistryLogins(serverId: ServerId) {
  return useQuery({ queryKey: ["registryLogins", serverId], queryFn: () => api.registryLogins(serverId) });
}

/**
 * Registry logins of one server: the list, then a form to add or change one.
 * With `initialRegistry` it opens on the form.
 */
export function RegistryDialog({ serverId, initialRegistry, onClose, onLoggedIn }: Props) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  /** `editing`: the login being changed; `null` for a new one. */
  const [form, setForm] = useState<{ editing: RegistryLogin | null } | null>(
    initialRegistry != null ? { editing: null } : null,
  );
  const [registry, setRegistry] = useState(initialRegistry ?? "");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [show, setShow] = useState(false);
  const [save, setSave] = useState(true);

  const logins = useRegistryLogins(serverId);
  const keychain =
    useQuery({ queryKey: ["secretStatus", null], queryFn: () => api.serverSecretStatus(null) }).data
      ?.keychainAvailable ?? true;
  const refresh = () => queryClient.invalidateQueries({ queryKey: ["registryLogins", serverId] });

  const login = useMutation({
    // Its variables hold the password: forgotten with the dialog.
    gcTime: 0,
    mutationFn: (input: { registry: string; username: string; password: string; save: boolean }) =>
      api.registryLogin(serverId, input),
    onSuccess: () => {
      void refresh();
      if (onLoggedIn) return onLoggedIn();
      closeForm();
    },
  });
  const logout = useMutation({
    mutationFn: (name: string) => api.registryLogout(serverId, name),
    onSettled: refresh,
  });
  const openForm = (editing: RegistryLogin | null) => {
    setRegistry(editing?.registry ?? "");
    setUsername(editing?.username ?? "");
    setPassword("");
    setShow(false);
    setSave(editing?.saved ?? true);
    logout.reset();
    setForm({ editing });
  };
  const closeForm = () => {
    setForm(null);
    setPassword("");
    login.reset();
  };

  // The dialog opens after React's autoFocus ran, so focus here.
  const registryRef = useRef<HTMLInputElement>(null);
  const usernameRef = useRef<HTMLInputElement>(null);
  const passwordRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (!form) return;
    (form.editing ? passwordRef : initialRegistry != null ? usernameRef : registryRef).current?.focus();
  }, [form, initialRegistry]);

  const fixedRegistry = initialRegistry != null || form?.editing != null;
  // One account per registry: a second one takes the place of the first.
  const replaced = form && !form.editing && logins.data?.find((l) => l.registry === typedRegistry(registry));
  const error = (login.error ?? logout.error) as unknown as CommandError | null;
  const ready = registry.trim() !== "" && username.trim() !== "" && password !== "";

  const errorText = (e: CommandError) => {
    if (e.code === "invalid" && e.field === "registry") return t("registry.invalid");
    if (e.code === "registryLoginFailed") return t("registry.failed", { message: e.message });
    const key = `errors.${e.code}`;
    return t(key) !== key ? t(key) : e.message;
  };

  return (
    <ModalDialog
      title={form?.editing ? t("registry.editTitle", { registry: form.editing.registry }) : form ? t("registry.addTitle") : t("registry.title")}
      busy={login.isPending}
      onClose={onClose}
      onSubmit={(e) => {
        e.preventDefault();
        if (form && ready && !login.isPending) {
          logout.reset();
          login.mutate({ registry: registry.trim(), username: username.trim(), password, save: keychain && save });
        }
      }}
      footer={
        <>
          <span className="spacer" />
          {/* Keys: a button must not turn into the submit button mid-click. */}
          {form ? (
            <>
              <button
                key="back"
                type="button"
                className="btn btn-lg"
                onClick={initialRegistry != null ? onClose : closeForm}
                disabled={login.isPending}
              >
                {t("actions.cancel")}
              </button>
              <button key="submit" type="submit" className="btn btn-lg btn-primary" disabled={!ready || login.isPending}>
                {login.isPending ? t("actions.working") : form.editing ? t("registry.save") : t("registry.submit")}
              </button>
            </>
          ) : (
            <>
              <button key="close" type="button" className="btn btn-lg" onClick={onClose}>
                {t("serverForm.close")}
              </button>
              <button key="add" type="button" className="btn btn-lg btn-primary" onClick={() => openForm(null)}>
                <Icon name="plus" />
                {t("registry.add")}
              </button>
            </>
          )}
        </>
      }
    >
      {form ? (
        <>
          <label className="field">
            <span>{t("registry.registry")}</span>
            <input
              className="mono"
              value={registry}
              onChange={(e) => setRegistry(e.target.value)}
              placeholder="ghcr.io"
              readOnly={fixedRegistry}
              ref={registryRef}
              spellCheck={false}
              autoCapitalize="off"
              autoComplete="off"
            />
            {!fixedRegistry && <span className="faint">{t("registry.hubHint")}</span>}
          </label>
          {replaced && (
            <p className="warn-text" role="status">
              {t("registry.replaces", { registry: replaced.registry, username: replaced.username })}
            </p>
          )}
          <label className="field">
            <span>{t("registry.username")}</span>
            <input
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              ref={usernameRef}
              spellCheck={false}
              autoCapitalize="off"
              autoComplete="off"
            />
          </label>
          <label className="field">
            <span>{t("registry.password")}</span>
            <span className="secret-input">
              <input
                ref={passwordRef}
                type={show ? "text" : "password"}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                autoComplete="off"
              />
              <button
                type="button"
                className="btn btn-icon secret-toggle"
                aria-label={show ? t("serverForm.hideSecret") : t("serverForm.showSecret")}
                aria-pressed={show}
                onClick={() => setShow((v) => !v)}
              >
                <Icon name={show ? "eyeOff" : "eye"} size={15} />
              </button>
            </span>
          </label>
          <label className="check">
            <input
              type="checkbox"
              checked={keychain && save}
              disabled={!keychain}
              onChange={(e) => setSave(e.target.checked)}
            />
            {t("serverForm.savePassword")}
          </label>
          {!keychain && <span className="hint">{t("serverForm.keychainUnavailable")}</span>}
        </>
      ) : logins.error ? (
        <p className="form-error" role="alert">
          {errorText(logins.error as unknown as CommandError)}
        </p>
      ) : !logins.data ? (
        <p className="faint">{t("loading")}</p>
      ) : logins.data.length === 0 ? (
        <p className="faint">{t("registry.none")}</p>
      ) : (
        <ul className="registry-list">
          {logins.data.map((l) => (
            <li key={l.registry}>
              <span className="registry-name">
                <span className="mono">{l.registry}</span>
                <span className="faint small">
                  {l.username}
                  {!l.saved && ` · ${t("registry.sessionOnly")}`}
                </span>
              </span>
              <button
                type="button"
                className="btn btn-sm"
                disabled={logout.isPending}
                onClick={() => openForm(l)}
                aria-label={t("registry.editOf", { registry: l.registry })}
              >
                {t("server.edit")}
              </button>
              <button
                type="button"
                className="btn btn-sm"
                disabled={logout.isPending}
                onClick={() => logout.mutate(l.registry)}
                aria-label={t("registry.logoutFrom", { registry: l.registry })}
              >
                {t("registry.logout")}
              </button>
            </li>
          ))}
        </ul>
      )}
      {error && (
        <p className="form-error" role="alert">
          {errorText(error)}
        </p>
      )}
      <p className="faint small">{t("registry.note")}</p>
    </ModalDialog>
  );
}

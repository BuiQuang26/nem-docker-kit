import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";

import { api } from "../api/client";
import type { CommandError, ServerId } from "../api/types";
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

/** Registry logins of one server: list, log out, and a form to log in. */
export function RegistryDialog({ serverId, initialRegistry, onClose, onLoggedIn }: Props) {
  const { t } = useTranslation();
  const queryClient = useQueryClient();
  const [registry, setRegistry] = useState(initialRegistry ?? "");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [show, setShow] = useState(false);
  const [save, setSave] = useState(true);

  const loginsKey = ["registryLogins", serverId];
  const logins = useQuery({ queryKey: loginsKey, queryFn: () => api.registryLogins(serverId) });
  const keychain =
    useQuery({ queryKey: ["secretStatus", null], queryFn: () => api.serverSecretStatus(null) }).data
      ?.keychainAvailable ?? true;
  const refresh = () => queryClient.invalidateQueries({ queryKey: loginsKey });

  const login = useMutation({
    // Its variables hold the password: forgotten with the dialog.
    gcTime: 0,
    mutationFn: (input: { registry: string; username: string; password: string; save: boolean }) =>
      api.registryLogin(serverId, input),
    onSuccess: () => {
      void refresh();
      if (onLoggedIn) return onLoggedIn();
      setRegistry("");
      setUsername("");
      setPassword("");
      login.reset();
    },
  });
  const logout = useMutation({
    mutationFn: (name: string) => api.registryLogout(serverId, name),
    onSettled: refresh,
  });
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
      title={t("registry.title")}
      busy={login.isPending}
      onClose={onClose}
      onSubmit={(e) => {
        e.preventDefault();
        if (ready && !login.isPending) {
          logout.reset();
          login.mutate({ registry: registry.trim(), username: username.trim(), password, save: keychain && save });
        }
      }}
      footer={
        <>
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onClose} disabled={login.isPending}>
            {t("serverForm.close")}
          </button>
          <button type="submit" className="btn btn-lg btn-primary" disabled={!ready || login.isPending}>
            {login.isPending ? t("actions.working") : t("registry.submit")}
          </button>
        </>
      }
    >
      {(logins.data?.length ?? 0) > 0 && (
        <ul className="registry-list">
          {logins.data!.map((l) => (
            <li key={l.registry}>
              <span className="mono">{l.registry}</span>
              <span className="faint small">
                {l.username}
                {!l.saved && ` · ${t("registry.sessionOnly")}`}
              </span>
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
      <label className="field">
        <span>{t("registry.registry")}</span>
        <input
          className="mono"
          value={registry}
          onChange={(e) => setRegistry(e.target.value)}
          placeholder="ghcr.io"
          readOnly={initialRegistry != null}
          autoFocus={initialRegistry == null}
          spellCheck={false}
          autoCapitalize="off"
          autoComplete="off"
        />
        {initialRegistry == null && <span className="faint">{t("registry.hubHint")}</span>}
      </label>
      <label className="field">
        <span>{t("registry.username")}</span>
        <input
          value={username}
          onChange={(e) => setUsername(e.target.value)}
          autoFocus={initialRegistry != null}
          spellCheck={false}
          autoCapitalize="off"
          autoComplete="off"
        />
      </label>
      <label className="field">
        <span>{t("registry.password")}</span>
        <span className="secret-input">
          <input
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
      {error && (
        <p className="form-error" role="alert">
          {errorText(error)}
        </p>
      )}
      <p className="faint small">{t("registry.note")}</p>
    </ModalDialog>
  );
}

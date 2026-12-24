import { useState } from "react";
import { useTranslation } from "react-i18next";

import type { ExecOptions } from "../api/terminal";
import { ModalDialog } from "./Modal";

// Same rules as `ExecTarget::validate` in nem-core.
const SHELL = /^[A-Za-z0-9/_.+][A-Za-z0-9/_.+-]*$/;
const USER = /^[A-Za-z0-9_.-]{1,64}(:[A-Za-z0-9_.-]{1,64})?$/;

/** Opens a container shell with a chosen shell and user. */
export function ExecDialog({
  name,
  onCancel,
  onOpen,
}: {
  name: string;
  onCancel: () => void;
  onOpen: (options: ExecOptions) => void;
}) {
  const { t } = useTranslation();
  const [shell, setShell] = useState("");
  const [user, setUser] = useState("");
  const s = shell.trim();
  const u = user.trim();
  const shellError = s !== "" && !SHELL.test(s);
  const userError = u !== "" && !USER.test(u);

  return (
    <ModalDialog
      title={t("exec.title", { name })}
      onClose={onCancel}
      onSubmit={(e) => {
        e.preventDefault();
        if (shellError || userError) return;
        onOpen({ shell: s || undefined, user: u || undefined });
      }}
      footer={
        <>
          <span className="spacer" />
          <button type="button" className="btn btn-lg" onClick={onCancel}>
            {t("actions.cancel")}
          </button>
          <button type="submit" className="btn btn-lg btn-primary" disabled={shellError || userError}>
            {t("exec.open")}
          </button>
        </>
      }
    >
      <label className="field">
        <span>{t("exec.shell")}</span>
        <input
          className="mono"
          value={shell}
          onChange={(e) => setShell(e.target.value)}
          placeholder={t("exec.shellPlaceholder")}
          spellCheck={false}
          autoCapitalize="off"
          autoComplete="off"
          autoFocus
          aria-invalid={shellError || undefined}
        />
        {shellError && (
          <span className="field-error" role="alert">
            {t("exec.shellError")}
          </span>
        )}
      </label>
      <label className="field">
        <span>{t("exec.user")}</span>
        <input
          className="mono"
          value={user}
          onChange={(e) => setUser(e.target.value)}
          placeholder={t("exec.userPlaceholder")}
          spellCheck={false}
          autoCapitalize="off"
          autoComplete="off"
          aria-invalid={userError || undefined}
        />
        {userError && (
          <span className="field-error" role="alert">
            {t("exec.userError")}
          </span>
        )}
      </label>
    </ModalDialog>
  );
}

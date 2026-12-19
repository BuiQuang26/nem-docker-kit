import { useEffect, useId, useRef } from "react";
import { useTranslation } from "react-i18next";

import { Icon } from "./Icon";

export function useModal() {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dlg = ref.current;
    if (dlg && !dlg.open) dlg.showModal();
  }, []);
  return ref;
}

interface ModalDialogProps {
  title: React.ReactNode;
  size?: "sm" | "lg";
  busy?: boolean;
  noValidate?: boolean;
  /** Extra controls placed between the title and the close button. */
  headExtra?: React.ReactNode;
  onClose: () => void;
  onSubmit: (e: React.FormEvent<HTMLFormElement>) => void;
  children: React.ReactNode;
  footer: React.ReactNode;
}

/**
 * Native `<dialog>` wrapper with a consistent header + close button,
 * Escape dismissal, and backdrop click-to-close (ignoring drags that
 * started inside the dialog).
 */
export function ModalDialog({
  title,
  size = "sm",
  busy = false,
  noValidate = false,
  headExtra,
  onClose,
  onSubmit,
  children,
  footer,
}: ModalDialogProps) {
  const { t } = useTranslation();
  const uid = useId();
  const ref = useModal();
  const backdropDown = useRef(false);

  const dismiss = () => {
    if (!busy) onClose();
  };

  return (
    <dialog
      ref={ref}
      className={size === "sm" ? "dialog dialog-sm" : "dialog"}
      aria-labelledby={`${uid}-title`}
      onCancel={(e) => {
        e.preventDefault();
        dismiss();
      }}
      onMouseDown={(e) => {
        backdropDown.current = e.target === ref.current;
      }}
      onClick={(e) => {
        if (backdropDown.current && e.target === ref.current) dismiss();
        backdropDown.current = false;
      }}
    >
      <form method="dialog" noValidate={noValidate} onSubmit={onSubmit}>
        <header className="dialog-head">
          <h1 id={`${uid}-title`}>{title}</h1>
          {headExtra}
          <button
            type="button"
            className="btn btn-icon dialog-close"
            aria-label={t("serverForm.close")}
            disabled={busy}
            onClick={dismiss}
          >
            <Icon name="close" size={16} />
          </button>
        </header>
        <div className="dialog-body">{children}</div>
        <footer className="dialog-foot">{footer}</footer>
      </form>
    </dialog>
  );
}

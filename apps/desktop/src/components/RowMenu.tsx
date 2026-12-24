import { useEffect, useRef, useState } from "react";

import { Icon } from "./Icon";

export interface RowMenuItem {
  label: string;
  danger?: boolean;
  disabled?: boolean;
  title?: string;
  onClick: () => void;
}

/** A "⋯" menu, fixed-positioned so a scrolling table cannot clip it. */
export function RowMenu({
  label,
  items,
  disabled,
}: {
  label: string;
  items: RowMenuItem[];
  disabled?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<React.CSSProperties>({});
  const wrap = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);

  const toggle = () => {
    if (open) {
      setOpen(false);
      return;
    }
    const r = button.current!.getBoundingClientRect();
    const right = window.innerWidth - r.right;
    const room = window.innerHeight - r.bottom;
    // About 36px per item: open upwards when it would not fit below.
    const needed = items.length * 36 + 16;
    setPos(
      room < needed && r.top > room
        ? { position: "fixed", right, bottom: window.innerHeight - r.top + 6, top: "auto" }
        : { position: "fixed", right, top: r.bottom + 6 },
    );
    setOpen(true);
  };

  useEffect(() => {
    if (!open) return;
    const close = (e: Event) => {
      if (!wrap.current?.contains(e.target as Node)) setOpen(false);
    };
    const onScroll = (e: Event) => {
      const target = e.target;
      if (target === document || (target instanceof Node && target.contains(button.current))) setOpen(false);
    };
    const dismiss = () => setOpen(false);
    document.addEventListener("mousedown", close);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", dismiss);
    wrap.current?.querySelector<HTMLButtonElement>('[role="menuitem"]:not(:disabled)')?.focus();
    return () => {
      document.removeEventListener("mousedown", close);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", dismiss);
    };
  }, [open]);

  return (
    <div
      className="menu-wrap"
      ref={wrap}
      onKeyDown={(e) => {
        if (!open) return;
        if (e.key === "Escape") {
          e.stopPropagation();
          setOpen(false);
          button.current?.focus();
          return;
        }
        const els = [...(wrap.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)') ?? [])];
        if (els.length === 0) return;
        const i = els.indexOf(document.activeElement as HTMLButtonElement);
        if (e.key === "ArrowDown") {
          e.preventDefault();
          els[(i + 1) % els.length]?.focus();
        } else if (e.key === "ArrowUp") {
          e.preventDefault();
          els[(i - 1 + els.length) % els.length]?.focus();
        } else if (e.key === "Home") {
          e.preventDefault();
          els[0]?.focus();
        } else if (e.key === "End") {
          e.preventDefault();
          els[els.length - 1]?.focus();
        }
      }}
    >
      <button
        ref={button}
        type="button"
        className="btn btn-icon"
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        disabled={disabled}
        onClick={toggle}
      >
        <Icon name="more" size={16} />
      </button>
      {open && (
        <div className="popover menu" role="menu" style={pos}>
          {items.map((item) => (
            <button
              key={item.label}
              type="button"
              role="menuitem"
              disabled={item.disabled}
              title={item.title}
              className={item.danger ? "danger-item" : undefined}
              onClick={() => {
                setOpen(false);
                item.onClick();
              }}
            >
              {item.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

import { useEffect, useId, useRef, useState } from "react";

import { Icon } from "./Icon";

export interface SelectOption<T extends string> {
  value: T;
  label: string;
  disabled?: boolean;
}

interface Props<T extends string> {
  id?: string;
  value: T;
  options: readonly SelectOption<T>[];
  onChange: (value: T) => void;
  variant?: "field" | "sm" | "sidebar";
  disabled?: boolean;
  autoFocus?: boolean;
  className?: string;
  "aria-label"?: string;
  "aria-labelledby"?: string;
}

/**
 * Custom dark-console dropdown replacing native `<select>` so both the
 * trigger and popup menu match the Graphite palette on macOS and Windows.
 */
export function Select<T extends string>({
  id,
  value,
  options,
  onChange,
  variant = "field",
  disabled = false,
  autoFocus = false,
  className,
  "aria-label": ariaLabel,
  "aria-labelledby": ariaLabelledBy,
}: Props<T>) {
  const listId = useId();
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<React.CSSProperties>({});
  const wrap = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);

  const selected = options.find((o) => o.value === value) ?? options[0];

  const openMenu = () => {
    if (disabled || options.length === 0) return;
    const r = trigger.current!.getBoundingClientRect();
    const estHeight = Math.min(options.length * 34 + 12, 260);
    const roomBelow = window.innerHeight - r.bottom - 8;
    const roomAbove = r.top - 8;
    const openUp = roomBelow < estHeight && roomAbove > roomBelow;
    const minWidth = Math.max(r.width, variant === "sm" ? 136 : r.width);
    const maxWidth = variant === "sm" ? Math.min(260, window.innerWidth - 16) : Math.max(r.width, Math.min(340, window.innerWidth - 16));
    const left = Math.max(8, Math.min(r.left, window.innerWidth - minWidth - 8));

    setPos(
      openUp
        ? {
            position: "fixed",
            left,
            right: "auto",
            bottom: window.innerHeight - r.top + 6,
            top: "auto",
            minWidth,
            maxWidth,
            maxHeight: Math.min(260, roomAbove),
          }
        : {
            position: "fixed",
            left,
            right: "auto",
            top: r.bottom + 6,
            minWidth,
            maxWidth,
            maxHeight: Math.min(260, roomBelow),
          },
    );
    setOpen(true);
  };

  const toggle = () => {
    if (open) setOpen(false);
    else openMenu();
  };

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!wrap.current?.contains(e.target as Node)) setOpen(false);
    };
    const onScroll = (e: Event) => {
      const target = e.target;
      // Don't close when scrolling inside the dropdown list itself.
      if (target instanceof Node && menu.current?.contains(target)) return;
      if (target === document || (target instanceof Node && target.contains(trigger.current))) {
        setOpen(false);
      }
    };
    const onResize = () => setOpen(false);
    document.addEventListener("mousedown", onDown);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onResize);

    // Focus the currently selected option (or first enabled option).
    const active =
      menu.current?.querySelector<HTMLButtonElement>('[role="option"][aria-selected="true"]:not(:disabled)') ??
      menu.current?.querySelector<HTMLButtonElement>('[role="option"]:not(:disabled)');
    active?.focus();

    return () => {
      document.removeEventListener("mousedown", onDown);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onResize);
    };
  }, [open]);

  const choose = (opt: SelectOption<T>) => {
    if (opt.disabled) return;
    setOpen(false);
    if (opt.value !== value) onChange(opt.value);
    trigger.current?.focus();
  };

  return (
    <div
      ref={wrap}
      className={`select-wrap select-${variant}${className ? ` ${className}` : ""}`}
      onKeyDown={(e) => {
        if (!open) return;
        if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          setOpen(false);
          trigger.current?.focus();
          return;
        }
        const els = [...(menu.current?.querySelectorAll<HTMLButtonElement>('[role="option"]:not(:disabled)') ?? [])];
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
        ref={trigger}
        id={id}
        type="button"
        role="combobox"
        className="select-trigger"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-label={ariaLabel}
        aria-labelledby={ariaLabelledBy}
        disabled={disabled}
        autoFocus={autoFocus}
        onClick={toggle}
        onKeyDown={(e) => {
          if (!open && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
            e.preventDefault();
            openMenu();
          }
        }}
      >
        <span className="select-value">{selected?.label ?? ""}</span>
        <span className="select-chevron" aria-hidden="true">
          <Icon name="chevronDown" size={13} />
        </span>
      </button>

      {open && (
        <div
          ref={menu}
          id={listId}
          className="popover select-menu"
          role="listbox"
          style={pos}
          onClick={(e) => e.stopPropagation()}
        >
          {options.map((opt) => {
            const isSelected = opt.value === value;
            return (
              <button
                key={opt.value}
                type="button"
                role="option"
                className={isSelected ? "select-option selected" : "select-option"}
                aria-selected={isSelected}
                disabled={opt.disabled}
                onClick={() => choose(opt)}
              >
                <span className="select-option-label">{opt.label}</span>
                {isSelected && (
                  <span className="select-check" aria-hidden="true">
                    <Icon name="check" size={13} />
                  </span>
                )}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

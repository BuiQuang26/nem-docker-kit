/**
 * WAI-ARIA arrow-key navigation (Left, Right, Home, End) for horizontal
 * `role="tablist"` containers with roving `tabIndex`.
 */
export function onTabListKeyDown<T extends string>(
  e: React.KeyboardEvent<HTMLElement>,
  tabs: readonly T[],
  active: T,
  onChange: (next: T) => void,
) {
  let idx = tabs.indexOf(active);
  if (idx < 0) return;
  if (e.key === "ArrowRight") idx = (idx + 1) % tabs.length;
  else if (e.key === "ArrowLeft") idx = (idx - 1 + tabs.length) % tabs.length;
  else if (e.key === "Home") idx = 0;
  else if (e.key === "End") idx = tabs.length - 1;
  else return;

  e.preventDefault();
  onChange(tabs[idx]);
  const buttons = e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="tab"]');
  buttons[idx]?.focus();
}

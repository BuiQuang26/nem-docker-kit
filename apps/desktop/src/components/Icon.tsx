// Small inline stroke icons (decorative: always aria-hidden).

const paths = {
  plus: "M12 5v14M5 12h14",
  search: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM20 20l-3.5-3.5",
  more: "M5 12h.01M12 12h.01M19 12h.01",
  edit: "M4 20h4L18.5 9.5a2.1 2.1 0 0 0-4-4L4 16v4zM13.5 6.5l4 4",
  power: "M12 3v8M7.1 6.3a7 7 0 1 0 9.8 0",
  terminal: "M4 5h16v14H4zM8 10l2.5 2L8 14M13 15h3",
  play: "M8 5.5v13l10-6.5z",
} as const;

export function Icon({ name, size = 14 }: { name: keyof typeof paths; size?: number }) {
  return (
    <svg
      aria-hidden="true"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={name === "more" ? 3 : 2}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d={paths[name]} />
    </svg>
  );
}

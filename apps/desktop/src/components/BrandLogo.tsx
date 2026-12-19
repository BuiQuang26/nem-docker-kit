import { useId } from "react";

interface Props {
  size?: number;
  className?: string;
}

/**
 * NEM Docker Kit brand mark ("Container Deck"):
 * two modular container blocks (one active accent blue) resting on a host deck,
 * set on a Graphite tile matching the app's dark console palette.
 */
export function BrandLogo({ size = 28, className }: Props) {
  const uid = useId();
  const bgId = `${uid}-bg`;
  const bdId = `${uid}-bd`;
  const acId = `${uid}-ac`;

  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      width={size}
      height={size}
      viewBox="0 0 64 64"
      fill="none"
      className={className}
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={bgId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#1e242e" />
          <stop offset="100%" stopColor="#11141a" />
        </linearGradient>
        <linearGradient id={bdId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#ffffff" stopOpacity="0.16" />
          <stop offset="100%" stopColor="#ffffff" stopOpacity="0.04" />
        </linearGradient>
        <linearGradient id={acId} x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stopColor="#5c9aff" />
          <stop offset="100%" stopColor="#2f6feb" />
        </linearGradient>
      </defs>
      <rect
        x="1.5"
        y="1.5"
        width="61"
        height="61"
        rx="14.5"
        fill={`url(#${bgId})`}
        stroke={`url(#${bdId})`}
        strokeWidth="1.5"
      />
      <rect x="15" y="16" width="15" height="14" rx="3.5" fill="#eef2f6" />
      <rect x="34" y="16" width="15" height="14" rx="3.5" fill={`url(#${acId})`} />
      <rect x="15" y="34" width="34" height="14" rx="3.5" fill="#c8d0dc" fillOpacity="0.92" />
    </svg>
  );
}

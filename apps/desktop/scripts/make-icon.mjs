// Generates the 1024×1024 source icon (app-icon.png) without extra deps:
// "Container Deck" minimalist mark on a Graphite dark tile with analytic
// SDF anti-aliasing, matching src/components/BrandLogo.tsx and public/favicon.svg.
// Then run `npm run tauri -- icon app-icon.png` to produce every platform size.
import { writeFileSync } from "node:fs";
import { deflateSync } from "node:zlib";

const S = 1024;
const px = Buffer.alloc(S * S * 4);

const clamp01 = (v) => (v < 0 ? 0 : v > 1 ? 1 : v);
const lerp = (a, b, t) => a + (b - a) * t;

// Signed distance to axis-aligned rounded rectangle (negative inside, positive outside).
function sdRoundRect(x, y, x0, y0, x1, y1, r) {
  const cx = (x0 + x1) * 0.5;
  const cy = (y0 + y1) * 0.5;
  const hx = (x1 - x0) * 0.5 - r;
  const hy = (y1 - y0) * 0.5 - r;
  const qx = Math.abs(x - cx) - hx;
  const qy = Math.abs(y - cy) - hy;
  return Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - r;
}

// Blend straight-alpha src over straight-alpha dst (returns [r, g, b, a]).
function blendOver(dst, sr, sg, sb, sa) {
  if (sa <= 0) return dst;
  const [dr, dg, db, da] = dst;
  const outA = sa + da * (1 - sa);
  if (outA <= 0) return [0, 0, 0, 0];
  return [
    (sr * sa + dr * da * (1 - sa)) / outA,
    (sg * sa + dg * da * (1 - sa)) / outA,
    (sb * sa + db * da * (1 - sa)) / outA,
    outA,
  ];
}

// Tile geometry: 864×864 body centered on 1024×1024 canvas (80px margin, r=196).
const MARGIN = 80;
const TILE_X0 = MARGIN;
const TILE_Y0 = MARGIN;
const TILE_X1 = S - MARGIN;
const TILE_Y1 = S - MARGIN;
const TILE_SIZE = TILE_X1 - TILE_X0;
const TILE_R = 196;
const BORDER_W = 12;

// Map 64×64 SVG glyph coordinates (inside the 61-unit tile) onto the 864px tile.
const SCALE = TILE_SIZE / 61;
const mapCoord = (u) => S * 0.5 + (u - 32) * SCALE;
const mapRect = (x, y, w, h, r) => [
  mapCoord(x),
  mapCoord(y),
  mapCoord(x + w),
  mapCoord(y + h),
  r * SCALE,
];

const blockLeft = mapRect(15, 16, 15, 14, 3.5);
const blockActive = mapRect(34, 16, 15, 14, 3.5);
const blockDeck = mapRect(15, 34, 34, 14, 3.5);

for (let y = 0; y < S; y++) {
  const py = y + 0.5;
  const ty = clamp01((py - TILE_Y0) / TILE_SIZE);

  // Tile vertical gradient: #1e242e -> #11141a
  const bgR = lerp(0x1e, 0x11, ty);
  const bgG = lerp(0x24, 0x14, ty);
  const bgB = lerp(0x2e, 0x1a, ty);
  // Subtle top-to-bottom specular border opacity: 0.18 -> 0.04
  const borderAlpha = lerp(0.18, 0.04, ty);

  for (let x = 0; x < S; x++) {
    const pxCoord = x + 0.5;
    const sdTile = sdRoundRect(pxCoord, py, TILE_X0, TILE_Y0, TILE_X1, TILE_Y1, TILE_R);
    const tileCov = clamp01(0.5 - sdTile);
    if (tileCov <= 0) continue;

    let col = [bgR, bgG, bgB, tileCov];

    // Inner specular rim
    const borderCov = tileCov * clamp01(0.5 + sdTile + BORDER_W);
    if (borderCov > 0) {
      col = blendOver(col, 255, 255, 255, borderCov * borderAlpha);
    }

    // Top-left container block: #eef2f6
    const sdL = sdRoundRect(pxCoord, py, ...blockLeft);
    const covL = clamp01(0.5 - sdL);
    if (covL > 0) {
      col = blendOver(col, 0xee, 0xf2, 0xf6, covL);
    }

    // Top-right active container block: diagonal gradient #5c9aff -> #2f6feb
    const sdA = sdRoundRect(pxCoord, py, ...blockActive);
    const covA = clamp01(0.5 - sdA);
    if (covA > 0) {
      const gx = clamp01((pxCoord - blockActive[0]) / (blockActive[2] - blockActive[0]));
      const gy = clamp01((py - blockActive[1]) / (blockActive[3] - blockActive[1]));
      const gt = (gx + gy) * 0.5;
      col = blendOver(
        col,
        lerp(0x5c, 0x2f, gt),
        lerp(0x9a, 0x6f, gt),
        lerp(0xff, 0xeb, gt),
        covA,
      );
    }

    // Bottom host deck block: #c8d0dc @ 92% opacity
    const sdD = sdRoundRect(pxCoord, py, ...blockDeck);
    const covD = clamp01(0.5 - sdD);
    if (covD > 0) {
      col = blendOver(col, 0xc8, 0xd0, 0xdc, covD * 0.92);
    }

    const i = (y * S + x) * 4;
    px[i] = Math.round(col[0]);
    px[i + 1] = Math.round(col[1]);
    px[i + 2] = Math.round(col[2]);
    px[i + 3] = Math.round(col[3] * 255);
  }
}

// PNG encoding: filter byte 0 per row, then zlib.
const raw = Buffer.alloc((S * 4 + 1) * S);
for (let y = 0; y < S; y++) px.copy(raw, y * (S * 4 + 1) + 1, y * S * 4, (y + 1) * S * 4);

const crcTable = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
const crc = (buf) => {
  let c = 0xffffffff;
  for (const b of buf) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
};
const chunk = (type, data) => {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const td = Buffer.concat([Buffer.from(type), data]);
  const c = Buffer.alloc(4);
  c.writeUInt32BE(crc(td));
  return Buffer.concat([len, td, c]);
};

const ihdr = Buffer.alloc(13);
ihdr.writeUInt32BE(S, 0);
ihdr.writeUInt32BE(S, 4);
ihdr[8] = 8; // bit depth
ihdr[9] = 6; // RGBA

const png = Buffer.concat([
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
  chunk("IHDR", ihdr),
  chunk("IDAT", deflateSync(raw, { level: 9 })),
  chunk("IEND", Buffer.alloc(0)),
]);

writeFileSync(new URL("../app-icon.png", import.meta.url), png);
console.log("wrote app-icon.png");

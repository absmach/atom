import { toHex } from "@atom/canvas/colour";

/** How light an `#rrggbb` is, as WCAG has it. */
function light(hex: string) {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = Number.parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** How well one is read on the other, from 1 to 21; null when not known. */
export function contrast(one: string, other: string) {
  const [a, b] = [toHex(one), toHex(other)];
  if (!a || !b) return null;
  const [low, high] = [light(a), light(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
}

/** `#rrggbb` of an opaque colour, as a picker has it; null for others. */
export function toHex(value: string): string | null {
  const v = value.trim().toLowerCase();
  if (/^#[0-9a-f]{6}$/.test(v)) return v;
  if (/^#[0-9a-f]{3}$/.test(v)) return v.replace(/[0-9a-f]/g, "$&$&");
  if (!globalThis.CSS?.supports?.("color", v)) return null;
  // Whatever way it is written, a browser draws it.
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const draw = canvas.getContext("2d");
  if (!draw) return null;
  draw.fillStyle = v;
  draw.fillRect(0, 0, 1, 1);
  const [r, g, b, a] = draw.getImageData(0, 0, 1, 1).data;
  if (a !== 255) return null;
  return `#${[r, g, b].map((n) => n.toString(16).padStart(2, "0")).join("")}`;
}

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

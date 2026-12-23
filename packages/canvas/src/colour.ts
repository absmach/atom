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

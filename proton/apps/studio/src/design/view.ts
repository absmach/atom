/** Where the graph is on the screen. */

import type { Layout, Node } from "./model";

/** As `proton-engine`'s layout has them. */
export const WIDTH = 250;
export const HEADER = 30;
export const ROW = 21;

/** Below this zoom a field cannot be read: its text is 11.5 at 1. */
export const READABLE = 0.6;

/** How large to write a name of `letters` in a box, to be read at `zoom`. */
export const nameSize = (letters: number, zoom: number) =>
  Math.min(14 / zoom, (WIDTH - 20) / (letters * 0.62));

export type View = { x: number; y: number; zoom: number };
export type Size = { w: number; h: number };

const within = (zoom: number) => Math.min(Math.max(zoom, 0.08), 2.5);

/** Zoom by `factor` with what is at (`x`, `y`) staying there. */
export function zoomAt(v: View, factor: number, x: number, y: number): View {
  const zoom = within(v.zoom * factor);
  const by = zoom / v.zoom;
  return { x: x - (x - v.x) * by, y: y - (y - v.y) * by, zoom };
}

/** The whole graph, no larger than it is drawn. */
export function fit(nodes: Node[], { w, h }: Size): View {
  if (nodes.length === 0 || w === 0) return { x: 0, y: 0, zoom: 1 };
  const left = Math.min(...nodes.map((n) => n.x));
  const top = Math.min(...nodes.map((n) => n.y));
  const right = Math.max(...nodes.map((n) => n.x + WIDTH));
  const bottom = Math.max(...nodes.map((n) => n.y + n.h));
  // Room for the controls above and the legend below.
  const [side, above, below] = [24, 64, 48];
  const zoom = within(
    Math.min(
      (w - 2 * side) / (right - left),
      (h - above - below) / (bottom - top),
      1,
    ),
  );
  return {
    x: (w - (left + right) * zoom) / 2,
    y: above + (h - above - below - (bottom - top) * zoom) / 2 - top * zoom,
    zoom,
  };
}

/** `node` in the middle of the room its card leaves. */
export function center(node: Node, v: View, size: Size, card: number): View {
  const free = size.w - card;
  const width = WIDTH * v.zoom;
  const left = free >= width + 40 ? (free - width) / 2 : 16;
  return {
    ...v,
    x: left - node.x * v.zoom,
    y: size.h / 2 - (node.y + node.h / 2) * v.zoom,
  };
}

/** The curve of a reference, from its field's row to the model's header. */
export function curve(
  { nodes }: Layout,
  from: number,
  to: number,
  row: number,
) {
  const [a, b] = [nodes[from], nodes[to]];
  const start = { x: a.x + WIDTH, y: a.y + HEADER + row * ROW + ROW / 2 };
  const end = { x: b.x - 7, y: b.y + HEADER / 2 };
  const bend = Math.max(Math.abs(end.x - start.x) / 2, 60);
  return {
    path: `M${start.x} ${start.y}C${start.x + bend} ${start.y} ${end.x - bend} ${end.y} ${end.x} ${end.y}`,
    middle: { x: (start.x + end.x) / 2, y: (start.y + end.y) / 2 - 6 },
  };
}

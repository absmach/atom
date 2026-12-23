/** A look as Tailwind's classes, for an app that has them. */

import type { Look } from "../looks";
import type { Swap } from "./edit";

// ---- As Tailwind's classes ----

/** The colours a shadcn theme has, which have classes by their own names. */
const TOKENS = new Set(
  "background foreground card card-foreground popover popover-foreground primary primary-foreground secondary secondary-foreground muted muted-foreground accent accent-foreground destructive border input ring".split(
    " ",
  ),
);
const SIZES: Record<string, string> = {
  "12px": "xs",
  "14px": "sm",
  "16px": "base",
  "18px": "lg",
  "20px": "xl",
  "24px": "2xl",
  "30px": "3xl",
};
const WEIGHTS: Record<string, string> = {
  "400": "normal",
  "500": "medium",
  "600": "semibold",
  "700": "bold",
};

const colour = (value: string) => {
  const name = /^var\(--([\w-]+)\)$/.exec(value)?.[1];
  if (name?.startsWith("color-")) return name.slice("color-".length);
  return name && TOKENS.has(name) ? name : `[${value.replace(/\s+/g, "_")}]`;
};
/** A length: a step of the scale of 4 pixels, or itself. */
const step = (value: string) => {
  const n = /^(-?\d+(?:\.\d+)?)px$/.exec(value)?.[1];
  if (n === undefined) return `[${value.replace(/\s+/g, "_")}]`;
  return Number(n) % 2 === 0 ? String(Number(n) / 4) : `[${n}px]`;
};
const named = (rest: string) =>
  TOKENS.has(rest.replace(/\/\d+$/, "")) ||
  /^(transparent|white|black|inherit|current)$/.test(rest) ||
  /^[a-z]+-\d{2,3}(\/\d+)?$/.test(rest) ||
  /^\[(#|var\(--|rgb|hsl|okl)/.test(rest);
const of =
  (prefix: RegExp, rest: (r: string) => boolean = () => true) =>
  (c: string) => {
    const m = prefix.exec(c);
    return !!m && rest(c.slice(m[0].length));
  };

const CLASSES: Record<string, (value: string | null) => Swap[]> = {};
const COLOURED: Record<string, RegExp> = {
  backgroundColor: /^bg-/,
  color: /^text-/,
};
const add = (
  key: string,
  owns: (c: string) => boolean,
  make: (value: string) => string,
) => {
  CLASSES[key] = (v) => [{ owns, value: v == null ? null : make(v) }];
};
add("backgroundColor", of(/^bg-/, named), (v) => `bg-${colour(v)}`);
add("color", of(/^text-/, named), (v) => `text-${colour(v)}`);
add(
  "fontSize",
  of(/^text-/, (r) => /^((xs|sm|base|lg|[2-9]?xl)$|\[\d)/.test(r)),
  (v) => `text-${SIZES[v] ?? `[${v}]`}`,
);
add(
  "fontWeight",
  of(/^font-/, (r) =>
    /^(thin|extralight|light|normal|medium|semibold|bold|extrabold|black)$/.test(
      r,
    ),
  ),
  (v) => `font-${WEIGHTS[v] ?? `[${v}]`}`,
);
add("fontStyle", of(/^(not-)?italic$/), (v) =>
  v === "italic" ? "italic" : "not-italic",
);
add(
  "textAlign",
  of(/^text-/, (r) => /^(left|center|right|justify|start|end)$/.test(r)),
  (v) => `text-${v}`,
);
add("borderRadius", of(/^rounded(?=$|-(?![trbl]{1,2}(-|$)))/), (v) =>
  v === "0px"
    ? "rounded-none"
    : v === "9999px"
      ? "rounded-full"
      : `rounded-${/^var\(--radius-(sm|md|lg|xl)\)$/.exec(v)?.[1] ?? `[${v}]`}`,
);
add("padding", of(/^p[xytrblse]?-/), (v) => `p-${step(v)}`);
add("margin", of(/^-?m[xytrblse]?-/), (v) => `m-${step(v)}`);
add("gap", of(/^gap-/), (v) => `gap-${step(v)}`);
add("width", of(/^w-/), (v) => `w-${step(v)}`);
add("height", of(/^h-/), (v) => `h-${step(v)}`);
CLASSES.translate = (v) => {
  const [x, y] = v == null ? [null, null] : v.split(" ");
  const one = (axis: string, n: string | null | undefined): Swap => ({
    owns: of(new RegExp(`^-?translate-${axis}-`)),
    value: n && n !== "0px" ? `translate-${axis}-[${n}]` : null,
  });
  return [one("x", x), one("y", y)];
};

/** A look as classes that take the place of those of their kind. `colours` are
 * the theme's own, by variable: only they tell `text-brand`, a colour, from
 * `text-display`, a size. */
export function asClasses(look: Look, colours: string[] = []): Swap[] {
  const own = new Set(colours.map((c) => c.replace(/^--(color-)?/, "")));
  return Object.entries(look).flatMap(([k, v]) => {
    const swaps = CLASSES[k]?.(v) ?? [];
    const prefix = COLOURED[k];
    if (!prefix) return swaps;
    const mine = of(prefix, (r) => own.has(r.replace(/\/\d+$/, "")));
    return swaps.map((s) => ({ ...s, owns: (c) => s.owns(c) || mine(c) }));
  });
}

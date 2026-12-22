// Quick changes to an element's look, as Tailwind classes of the app's theme:
// each group is one choice, and choosing replaces what the group had. Only
// classes without a variant (`hover:`, `md:`) are the group's: those stay.

export type Group = {
  key: string;
  label: string;
  /** The classes it offers, by what they show as. */
  choices: { label: string; value: string }[];
  /** Whether a class without a variant is the group's. */
  owns: (c: string) => boolean;
  /** Choices shown as colours. */
  swatch?: boolean;
};

const TOKENS = [
  "background",
  "foreground",
  "card",
  "card-foreground",
  "popover",
  "popover-foreground",
  "primary",
  "primary-foreground",
  "secondary",
  "secondary-foreground",
  "muted",
  "muted-foreground",
  "accent",
  "accent-foreground",
  "destructive",
  "border",
  "transparent",
  "white",
  "black",
  "inherit",
  "current",
];
/** A colour: a token of the theme, or a step of Tailwind's palette. */
const colour = (name: string) =>
  TOKENS.includes(name.replace(/\/\d+$/, "")) ||
  /^[a-z]+-\d{2,3}(\/\d+)?$/.test(name);

const of = (prefix: string, test: (rest: string) => boolean) => (c: string) =>
  c.startsWith(prefix) && test(c.slice(prefix.length));

export const GROUPS: Group[] = [
  {
    key: "background",
    label: "Fill",
    swatch: true,
    owns: of("bg-", colour),
    choices: [
      "card",
      "muted",
      "accent",
      "primary",
      "secondary",
      "destructive",
    ].map((t) => ({ label: t, value: `bg-${t}` })),
  },
  {
    key: "color",
    label: "Text",
    swatch: true,
    owns: of("text-", colour),
    choices: [
      "foreground",
      "muted-foreground",
      "primary",
      "destructive",
      "primary-foreground",
    ].map((t) => ({ label: t, value: `text-${t}` })),
  },
  {
    key: "size",
    label: "Size",
    owns: of("text-", (r) => /^(xs|sm|base|lg|[2-9]?xl)$/.test(r)),
    choices: ["xs", "sm", "base", "lg", "xl", "2xl", "3xl"].map((s) => ({
      label: s,
      value: `text-${s}`,
    })),
  },
  {
    key: "weight",
    label: "Weight",
    owns: of("font-", (r) =>
      /^(thin|extralight|light|normal|medium|semibold|bold|extrabold|black)$/.test(
        r,
      ),
    ),
    choices: ["normal", "medium", "semibold", "bold"].map((w) => ({
      label: w,
      value: `font-${w}`,
    })),
  },
  {
    key: "align",
    label: "Align",
    owns: of("text-", (r) => /^(left|center|right|justify|start|end)$/.test(r)),
    choices: ["left", "center", "right"].map((a) => ({
      label: a,
      value: `text-${a}`,
    })),
  },
  {
    key: "radius",
    label: "Corners",
    owns: (c) => /^rounded(-(none|xs|sm|md|lg|xl|2xl|3xl|full))?$/.test(c),
    choices: ["none", "sm", "md", "lg", "xl", "full"].map((r) => ({
      label: r,
      value: `rounded-${r}`,
    })),
  },
  {
    key: "padding",
    label: "Padding",
    owns: (c) => /^p-(\d+(\.5)?|px)$/.test(c),
    choices: ["0", "1", "2", "3", "4", "6", "8"].map((p) => ({
      label: p,
      value: `p-${p}`,
    })),
  },
];

const words = (classes: string) => classes.split(/\s+/).filter(Boolean);

/** The group's class in `classes`, or none. */
export function chosen(classes: string, group: Group): string | null {
  return words(classes).find((c) => !c.includes(":") && group.owns(c)) ?? null;
}

/** `classes` with the group's class `value`, or none of it. What the group
 * had goes, and the new one takes the first of its places. */
export function choose(classes: string, group: Group, value: string | null) {
  const all = words(classes);
  const at = all.findIndex((c) => !c.includes(":") && group.owns(c));
  const kept = all.filter((c) => c.includes(":") || !group.owns(c));
  if (value) kept.splice(at < 0 ? kept.length : at, 0, value);
  return kept.join(" ");
}

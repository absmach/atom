/**
 * How an element looks, by the properties of its style: what a toolbar offers
 * of each. A colour is best a variable of the app's own theme, so that it
 * follows the theme; any other is written as it is, `#rrggbb`.
 */

/** Properties by their `CSSStyleDeclaration` names; null takes one away. */
export type Look = Record<string, string | null>;

export type Choice = { label: string; value: string };
export type Group = {
  key: string;
  label: string;
  /** Choices, but for colours, which are the theme's and any other. */
  choices?: Choice[];
  colour?: boolean;
  /** Any number of pixels too. */
  pixels?: boolean;
};

const px = (...sizes: number[]): Choice[] =>
  sizes.map((n) => ({ label: String(n), value: `${n}px` }));

export const GROUPS: Group[] = [
  { key: "backgroundColor", label: "Fill", colour: true },
  { key: "color", label: "Text", colour: true },
  {
    key: "fontSize",
    label: "Size",
    choices: px(12, 14, 16, 18, 20, 24, 30),
    pixels: true,
  },
  {
    key: "fontWeight",
    label: "Weight",
    choices: [
      { label: "Normal", value: "400" },
      { label: "Medium", value: "500" },
      { label: "Semibold", value: "600" },
      { label: "Bold", value: "700" },
    ],
  },
  {
    key: "fontStyle",
    label: "Style",
    choices: [
      { label: "Normal", value: "normal" },
      { label: "Italic", value: "italic" },
    ],
  },
  {
    key: "textAlign",
    label: "Align",
    choices: ["left", "center", "right"].map((value) => ({
      label: value[0].toUpperCase() + value.slice(1),
      value,
    })),
  },
  {
    key: "borderRadius",
    label: "Corners",
    choices: [...px(0, 4, 8, 12, 16), { label: "Full", value: "9999px" }],
    pixels: true,
  },
  {
    key: "padding",
    label: "Padding",
    choices: px(0, 4, 8, 12, 16, 24, 32),
    pixels: true,
  },
  {
    key: "margin",
    label: "Margin",
    choices: px(0, 4, 8, 12, 16, 24, 32),
    pixels: true,
  },
  {
    key: "gap",
    label: "Gap",
    choices: px(0, 4, 8, 12, 16, 24),
    pixels: true,
  },
  { key: "width", label: "Width", pixels: true },
  { key: "height", label: "Height", pixels: true },
];

/** A look in words, for people and agents. */
export function inWords(look: Look): string {
  return Object.entries(look)
    .map(([k, v]) => {
      const label =
        GROUPS.find((g) => g.key === k)?.label.toLowerCase() ??
        (k === "translate" ? "offset" : k);
      return v == null
        ? `take away its ${label}`
        : `set its ${label} to ${v.replace(/^var\(--([\w-]+)\)$/, "$1")}`;
    })
    .join(", ");
}

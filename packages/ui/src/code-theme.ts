import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { tags as t } from "@lezer/highlight";
import { EditorView } from "@uiw/react-codemirror";

/** Code in the colours of the page, which know of light and dark. */
export const codeTheme = [
  EditorView.theme({
    "&": { color: "var(--foreground)", backgroundColor: "transparent" },
    ".cm-content": { caretColor: "var(--foreground)" },
    ".cm-cursor": { borderLeftColor: "var(--foreground)" },
    "& > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, &.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-content ::selection":
      { backgroundColor: "color-mix(in oklab, var(--ring) 30%, transparent)" },
    ".cm-selectionMatch": { backgroundColor: "var(--tint)" },
    ".cm-activeLine, .cm-activeLineGutter": {
      backgroundColor: "color-mix(in srgb, var(--muted) 60%, transparent)",
    },
    ".cm-gutters": {
      color: "var(--muted-foreground)",
      backgroundColor: "var(--muted)",
      borderColor: "var(--border)",
    },
    ".cm-tooltip": {
      color: "var(--popover-foreground)",
      backgroundColor: "var(--popover)",
      border: "1px solid var(--border)",
      borderRadius: "8px",
      overflow: "hidden",
    },
    ".cm-tooltip.cm-tooltip-autocomplete > ul": {
      fontFamily: "var(--font-code)",
    },
    ".cm-tooltip.cm-tooltip-autocomplete > ul > li": { padding: "2px 8px" },
    ".cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected]": {
      color: "var(--link)",
      backgroundColor: "var(--tint)",
    },
    ".cm-completionIcon": { display: "none" },
  }),
  syntaxHighlighting(
    HighlightStyle.define([
      { tag: t.keyword, color: "var(--link)", fontWeight: "600" },
      { tag: t.typeName, color: "var(--code-type)" },
      { tag: t.string, color: "var(--code-string)" },
      { tag: [t.meta, t.propertyName], color: "var(--code-number)" },
      { tag: t.special(t.string), color: "var(--foreground)" },
      { tag: [t.number, t.bool, t.null], color: "var(--code-number)" },
      { tag: t.comment, color: "var(--muted-foreground)", fontStyle: "italic" },
      { tag: [t.punctuation, t.operator], color: "var(--muted-foreground)" },
    ]),
  ),
];

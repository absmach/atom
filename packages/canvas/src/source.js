// Changes to an element where it is written, by its mark: the text between
// its tags, and its `className` when that is a plain string. The file is read
// by a parser of TypeScript and JSX, and only the characters of what changes
// are replaced: the rest of the file stays as it was written, byte for byte.
// What cannot be changed safely says why, and goes to an agent instead.
//
// For browsers and Node alike: a page loads it when a change is made.

import { parse } from "@babel/parser";

/**
 * @param {string} source the file's text
 * @param {string} at the mark: `file:line:column`, line from 1, column from 0
 * @param {{ text?: string | null, was?: string | null, classes?: string | null }} change
 *   `was` is the text the element showed, which the source must say too.
 *   Null is no change, as undefined is: JSON has no undefined.
 * @returns {{ text: string } | { refused: string }}
 */
export function change(source, at, { text, was, classes }) {
  const place = /:(\d+):(\d+)$/.exec(at);
  if (!place) return { refused: "the mark names no place" };
  const line = Number(place[1]);
  const column = Number(place[2]);
  if (line > source.split("\n").length)
    return {
      refused: "the file is shorter than the mark says: it changed since",
    };
  let tree;
  try {
    tree = parse(source, {
      sourceType: "module",
      plugins: ["jsx", "typescript"],
      errorRecovery: false,
    });
  } catch (e) {
    return { refused: `the file does not parse: ${e.message}` };
  }
  const element = find(tree.program, line, column);
  if (!element)
    return {
      refused: "no element begins where the mark says: the file changed since",
    };
  /** Replacements, as [start, end, text], applied from the last. */
  const edits = [];
  if (classes != null) {
    const refused = classesEdit(element.openingElement, classes, edits);
    if (refused) return { refused };
  }
  if (text != null) {
    const refused = textEdit(source, element, text, was, edits);
    if (refused) return { refused };
  }
  let out = source;
  for (const [start, end, put] of edits.sort((a, b) => b[0] - a[0]))
    out = out.slice(0, start) + put + out.slice(end);
  return { text: out };
}

/** The JSX element that begins at `line`:`column`. */
function find(node, line, column) {
  /** @type {any} */
  let found = null;
  const visit = (n) => {
    if (found || !n || typeof n.type !== "string") return;
    const start = n.loc?.start;
    const end = n.loc?.end;
    // Only what holds the place is looked into.
    if (start && end) {
      const before =
        start.line > line || (start.line === line && start.column > column);
      const after =
        end.line < line || (end.line === line && end.column <= column);
      if (before || after) return;
    }
    if (
      n.type === "JSXElement" &&
      start.line === line &&
      start.column === column
    ) {
      found = n;
      return;
    }
    for (const key in n) {
      if (key === "loc" || key === "start" || key === "end" || key === "extra")
        continue;
      const v = n[key];
      if (Array.isArray(v)) for (const c of v) visit(c);
      else if (v && typeof v === "object") visit(v);
    }
  };
  visit(node);
  return found;
}

/** A value of `className` in JSX: quoted where it can be, in braces where
 * it has a quote, since JSX strings have no escapes. */
function classValue(classes) {
  if (!classes.includes('"')) return `"${classes}"`;
  if (!classes.includes("'")) return `'${classes}'`;
  return `{${JSON.stringify(classes)}}`;
}

function classesEdit(open, classes, edits) {
  if (/[\n\r]/.test(classes)) return "classes are one line";
  const attributes = open.attributes;
  if (attributes.some((a) => a.type === "JSXSpreadAttribute"))
    return "it takes props from elsewhere, which may set its className";
  const named = attributes.filter(
    (a) => a.type === "JSXAttribute" && a.name.name === "className",
  );
  if (named.length > 1) return "it has its className twice";
  const attr = named[0];
  if (!attr) {
    // After its name and its type arguments, if it has those.
    const after = open.typeArguments ?? open.typeParameters ?? open.name;
    edits.push([after.end, after.end, ` className=${classValue(classes)}`]);
    return null;
  }
  const value = attr.value;
  const plain =
    value?.type === "StringLiteral" ||
    (value?.type === "JSXExpressionContainer" &&
      (value.expression.type === "StringLiteral" ||
        (value.expression.type === "TemplateLiteral" &&
          value.expression.expressions.length === 0)));
  if (!plain) return "its className is worked out by code";
  edits.push([value.start, value.end, classValue(classes)]);
  return null;
}

/** Whitespace as a page shows it: runs of it are one space. */
const shown = (s) => s.replace(/\s+/g, " ").trim();

function textEdit(source, element, text, was, edits) {
  if (element.openingElement.selfClosing) return "it has no text of its own";
  const children = element.children;
  if (children.some((c) => c.type === "JSXElement" || c.type === "JSXFragment"))
    return "it holds other elements: point at the text itself";
  if (children.some((c) => c.type !== "JSXText"))
    return "its text is worked out by code";
  if (/[<>{}]/.test(text))
    return "the new text has <, >, { or }, which JSX reads as code";
  if (/[\n\r]/.test(text)) return "the new text is more than one line";
  const start = element.openingElement.end;
  const end = element.closingElement.start;
  const inside = source.slice(start, end);
  // The page shows the text with entities read: so must the comparison.
  const said = children.map((c) => c.value).join("");
  if (was != null && shown(said) !== shown(was))
    return "its text in the source is not what the page shows";
  // A bare & is text, but one that reads as an entity would change it.
  const safe = text.replace(/&(?=[#\w]+;)/g, "&amp;");
  const lead = inside.match(/^\s*/)[0];
  const trail = inside.slice(lead.length).match(/\s*$/)[0];
  edits.push([start, end, lead + safe + trail]);
  return null;
}

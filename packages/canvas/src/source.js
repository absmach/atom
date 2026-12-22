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
  const read = locate(source, at);
  if ("refused" in read) return read;
  const { element } = read;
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
  return { text: apply(source, edits) };
}

/** `source` with the replacements `[start, end, text]` made, from the last. */
function apply(source, edits) {
  let out = source;
  for (const [start, end, put] of edits.sort((a, b) => b[0] - a[0]))
    out = out.slice(0, start) + put + out.slice(end);
  return out;
}

function read(source) {
  return parse(source, {
    sourceType: "module",
    plugins: ["jsx", "typescript"],
    errorRecovery: false,
  });
}

/** The file's tree, and the element the mark `at` names with its parent. */
function locate(source, at) {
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
    tree = read(source);
  } catch (e) {
    return { refused: `the file does not parse: ${e.message}` };
  }
  const found = find(tree.program, line, column);
  if (!found)
    return {
      refused: "no element begins where the mark says: the file changed since",
    };
  return { tree, element: found.element, parent: found.parent };
}

/** The JSX element that begins at `line`:`column`, and what holds it. */
function find(node, line, column) {
  /** @type {any} */
  let found = null;
  const visit = (n, parent) => {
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
      found = { element: n, parent };
      return;
    }
    for (const key in n) {
      if (key === "loc" || key === "start" || key === "end" || key === "extra")
        continue;
      const v = n[key];
      if (Array.isArray(v)) for (const c of v) visit(c, n);
      else if (v && typeof v === "object") visit(v, n);
    }
  };
  visit(node, null);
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

// ---- Structure: elements added, copied, grouped and taken away ----

/** What `insert` puts in, by name: plain elements in the theme's classes. */
export const PIECES = {
  text: "<p>New text</p>",
  heading: '<h2 className="text-lg font-semibold">Heading</h2>',
  button:
    '<button type="button" className="rounded-md bg-primary px-3 py-1.5 text-primary-foreground">Button</button>',
  box: '<div className="rounded-md border p-4">Box</div>',
};

/**
 * Change what the element at the mark is made of, or where it stands.
 *
 * - `duplicate`: a copy right after it.
 * - `remove`: it goes, with the line it stood on.
 * - `group`: it goes into a box of its own (a `div`), to style and move
 *   together.
 * - `insert`: a new piece (`PIECES`, or `jsx` copied from elsewhere) `after`
 *   it, or `inside` it as its last.
 *
 * What is copied stays where its component's code can still read it: a copy
 * next to the element, and a paste only of plain elements whose components
 * the file has.
 *
 * @param {string} source the file's text
 * @param {string} at the mark, as for `change`
 * @param {{ kind: "duplicate" | "remove" | "group" } |
 *   { kind: "insert", where: "after" | "inside", piece?: string, jsx?: string }} op
 * @returns {{ text: string } | { refused: string }}
 */
export function shape(source, at, op) {
  const read = locate(source, at);
  if ("refused" in read) return read;
  const { tree, element, parent } = read;
  const among =
    parent?.type === "JSXElement" || parent?.type === "JSXFragment"
      ? null
      : "it is a value of the component's code, not one element among others: group it, or point at what holds it";
  const indent = lineIndent(source, element.start);
  switch (op.kind) {
    case "duplicate": {
      if (among) return { refused: among };
      const copy = source.slice(element.start, element.end);
      const gap = indent == null ? " " : `\n${indent}`;
      return {
        text: apply(source, [[element.end, element.end, gap + copy]]),
      };
    }
    case "remove": {
      if (among) return { refused: among };
      const [start, end] = wholeLines(source, element.start, element.end);
      return { text: apply(source, [[start, end, ""]]) };
    }
    case "group": {
      const own = source.slice(element.start, element.end);
      const put =
        indent == null
          ? `<div>${own}</div>`
          : `<div>\n${indent}  ${shift(own, "  ")}\n${indent}</div>`;
      return { text: apply(source, [[element.start, element.end, put]]) };
    }
    case "insert": {
      const piece = op.jsx ?? PIECES[op.piece ?? ""];
      if (!piece) return { refused: `there is no piece called ${op.piece}` };
      const why = pastable(tree, piece);
      if (why) return { refused: why };
      if (op.where === "inside") {
        if (element.openingElement.selfClosing)
          return { refused: "it holds nothing: put it after instead" };
        const close = element.closingElement.start;
        const lineStart = source.lastIndexOf("\n", close - 1) + 1;
        const before = source.slice(lineStart, close);
        if (before.trim() === "")
          return {
            text: apply(source, [
              [
                lineStart,
                lineStart,
                `${before}  ${shift(piece, `${before}  `)}\n`,
              ],
            ]),
          };
        return { text: apply(source, [[close, close, piece]]) };
      }
      if (among) return { refused: among };
      const gap = indent == null ? " " : `\n${indent}`;
      const put = gap + shift(piece, indent ?? "");
      return { text: apply(source, [[element.end, element.end, put]]) };
    }
    default:
      return { refused: "no such change" };
  }
}

/** `text` with `by` put before each of its lines but the first that have
 * anything on them. */
function shift(text, by) {
  return by ? text.replace(/\n(?=[^\n])/g, `\n${by}`) : text;
}

/** The whitespace the element's line starts with, when nothing else is
 * before it there; null when it shares the line. */
function lineIndent(source, start) {
  const lineStart = source.lastIndexOf("\n", start - 1) + 1;
  const before = source.slice(lineStart, start);
  return before.trim() === "" ? before : null;
}

/** `start`..`end` grown to the whole lines it fills, when nothing else is on
 * them; else as it is. */
function wholeLines(source, start, end) {
  const lineStart = source.lastIndexOf("\n", start - 1) + 1;
  const nl = source.indexOf("\n", end);
  const lineEnd = nl === -1 ? source.length : nl + 1;
  const alone =
    source.slice(lineStart, start).trim() === "" &&
    source.slice(end, nl === -1 ? source.length : nl).trim() === "";
  return alone ? [lineStart, lineEnd] : [start, end];
}

/**
 * Why `jsx` cannot be put in the file of `tree`, or null: it is one element,
 * reads no values of a component's code, and its components are ones the
 * file has.
 */
function pastable(tree, jsx) {
  let piece;
  try {
    piece = parse(`(${jsx})`, { plugins: ["jsx", "typescript"] }).program
      .body[0];
  } catch {
    return "what is pasted is not one element";
  }
  if (piece?.type !== "ExpressionStatement")
    return "what is pasted is not one element";
  const root = piece.expression;
  if (root.type !== "JSXElement" && root.type !== "JSXFragment")
    return "what is pasted is not one element";
  const has = new Set();
  for (const s of tree.program.body) {
    const d =
      s.type === "ExportNamedDeclaration" ||
      s.type === "ExportDefaultDeclaration"
        ? s.declaration
        : s;
    if (!d) continue;
    if (d.type === "ImportDeclaration")
      for (const x of d.specifiers) has.add(x.local.name);
    else if (
      d.type === "FunctionDeclaration" ||
      d.type === "ClassDeclaration"
    ) {
      if (d.id) has.add(d.id.name);
    } else if (d.type === "VariableDeclaration")
      for (const x of d.declarations)
        if (x.id.type === "Identifier") has.add(x.id.name);
  }
  let why = null;
  const visit = (n) => {
    if (why || !n || typeof n.type !== "string") return;
    if (n.type === "JSXExpressionContainer") {
      const e = n.expression;
      const plain =
        e.type === "JSXEmptyExpression" ||
        e.type === "StringLiteral" ||
        (e.type === "TemplateLiteral" && e.expressions.length === 0);
      if (!plain) {
        why = "it reads values of its component's code, which are not here";
        return;
      }
    }
    if (n.type === "JSXOpeningElement") {
      let name = n.name;
      while (name.type === "JSXMemberExpression") name = name.object;
      const tag = name.type === "JSXIdentifier" ? name.name : "";
      if (/^[A-Z]/.test(tag) && !has.has(tag)) {
        why = `it uses ${tag}, which this file does not have`;
        return;
      }
    }
    for (const key in n) {
      if (key === "loc" || key === "start" || key === "end" || key === "extra")
        continue;
      const v = n[key];
      if (Array.isArray(v)) for (const c of v) visit(c);
      else if (v && typeof v === "object") visit(v);
    }
  };
  visit(root);
  return why;
}

/** The element's own source, as `copy` takes it, or why not. */
export function copy(source, at) {
  const read = locate(source, at);
  if ("refused" in read) return read;
  const { element } = read;
  const jsx = source.slice(element.start, element.end);
  // Lines after the first lose the indent they had there.
  const indent = lineIndent(source, element.start) ?? "";
  return { text: indent ? jsx.replaceAll(`\n${indent}`, "\n") : jsx };
}

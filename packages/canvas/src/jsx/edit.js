// Changes to an element where it is written, by its mark: its words, its look
// as classes or as its `style`, and where it stands among the others. The
// file is read by a parser of TypeScript and JSX, and only the characters of
// what changes are replaced: the rest of the file stays as it was written,
// byte for byte. What cannot be changed safely says why, and goes to an agent
// instead.
//
// For browsers and Node alike: a page loads it when a change is made.

import { parse } from "@babel/parser";
import { PIECES } from "./pieces.js";

/**
 * @param {string} source the file's text
 * @param {string} at the mark: `file:line:column`, line from 1, column from 0
 * @param {{ text?: string | null, was?: string | null,
 *   classes?: string | null,
 *   swap?: { owns: (c: string) => boolean, value: string | null }[] | null,
 *   style?: Record<string, string | null> | null,
 *   passes?: boolean }} change
 *   `was` is the text the element showed, which the source must say too.
 *   `classes` is all of them; `swap` puts one in the place of those it owns,
 *   in a `cn(…)` too; `style` sets or takes away properties of its `style`.
 *   `passes` says that the component written there hands on what it is given,
 *   so that it takes classes and a style though it has none yet.
 *   Null is no change, as undefined is: JSON has no undefined.
 * @returns {{ text: string, edits: [number, number, string][] } | { refused: string }}
 */
export function change(source, at, asked) {
  const { text, was, classes, swap, style, passes } = asked;
  const read = locate(source, at);
  if ("refused" in read) return read;
  const { element } = read;
  /** Replacements, as [start, end, text], applied from the last. */
  const edits = [];
  const refused =
    (classes != null &&
      classesEdit(element.openingElement, classes, edits, passes)) ||
    (swap?.length && swapEdit(element.openingElement, swap, edits, passes)) ||
    (style != null &&
      styleEdit(element.openingElement, style, edits, passes)) ||
    (text != null && textEdit(element, text, was, edits));
  return refused ? { refused } : done(source, edits);
}

/** What a change gives: the file's new text, and what was replaced in it. */
function done(source, edits) {
  return { text: apply(source, edits), edits };
}

/** `source` with the replacements `[start, end, text]` made, from the last. */
function apply(source, edits) {
  let out = source;
  for (const [start, end, put] of edits.sort((a, b) => b[0] - a[0]))
    out = out.slice(0, start) + put + out.slice(end);
  return out;
}

/** A name for what a file says: another once a character of it changes. Who
 * serves the page tells it with each place, so it is worked out there too
 * (`run/gateway.rs`): its length in bytes, and their FNV-1a hash. */
export function versionOf(text) {
  const bytes = new TextEncoder().encode(text);
  let hash = 0x811c9dc5;
  for (const b of bytes) hash = Math.imul(hash ^ b, 0x01000193);
  return `${bytes.length}-${(hash >>> 0).toString(16)}`;
}

/** Where a mark is in `source`, as an offset; null when it is not. */
function offsetOf(source, at) {
  const place = /:(\d+):(\d+)$/.exec(at);
  if (!place) return null;
  let start = 0;
  for (let line = 1; line < Number(place[1]); line++) {
    start = source.indexOf("\n", start) + 1;
    if (!start) return null;
  }
  return start + Number(place[2]);
}

/** The mark of an offset in `source`, in the file that `at` is in. */
function markOf(source, offset, at) {
  const before = source.slice(0, offset);
  const line = before.split("\n").length;
  const column = offset - (before.lastIndexOf("\n") + 1);
  return `${at.replace(/:\d+:\d+$/, "")}:${line}:${column}`;
}

/** Where a mark of `source` is once `edits` are made in it, also in what they
 * moved or put in a box; null when what was there went. */
export function remap(source, edits, at) {
  const offset = offsetOf(source, at);
  if (offset == null) return null;
  /** How far the edits before `place` push it. */
  const by = (place, but) =>
    edits
      .filter((e) => e !== but && e[1] <= place)
      .reduce((n, [start, end, put]) => n + put.length - (end - start), 0);
  let to = offset + by(offset);
  const gone = edits.find(([s, e]) => s <= offset && offset < e);
  if (gone) {
    // Put in again, it differs by the indent of its lines only.
    const solid = (text) => text.replace(/\s+/g, "");
    const was = solid(source.slice(gone[0], gone[1]));
    const again = edits.find(([, , put]) => solid(put).includes(was));
    if (!was || !again) return null;
    const [start, , put] = again;
    const nth =
      solid(put).indexOf(was) + solid(source.slice(gone[0], offset)).length;
    const inside = [...put.matchAll(/\S/g)][nth].index;
    to = start + inside + by(start, again);
  }
  return markOf(apply(source, [...edits]), to, at);
}

/** Where in the copy at `copy` the part is that the element at `at`, copied
 * from, has at `part`: `source` holds both, and they say the same. */
export function counterpart(source, at, copy, part) {
  const [from, to, inner] = [at, copy, part].map((m) => offsetOf(source, m));
  return markOf(source, to + inner - from, at);
}

/** The edits that take `edits` of `source` back, in what they gave. */
export function inverse(source, edits) {
  let by = 0;
  return [...edits]
    .sort((a, b) => a[0] - b[0])
    .map(([start, end, put]) => {
      const from = start + by;
      by += put.length - (end - start);
      return [from, from + put.length, source.slice(start, end)];
    });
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
  return { tree, ...found };
}

/** The JSX element that begins at `line`:`column`, and all that holds it,
 * from the outermost. */
function find(node, line, column) {
  /** @type {any} */
  let found = null;
  const visit = (n, within) => {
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
      found = { element: n, within };
      return;
    }
    const inside = [...within, n];
    for (const key in n) {
      if (key === "loc" || key === "start" || key === "end" || key === "extra")
        continue;
      const v = n[key];
      if (Array.isArray(v)) for (const c of v) visit(c, inside);
      else if (v && typeof v === "object") visit(v, inside);
    }
  };
  visit(node, []);
  return found;
}

/** A value of `className` in JSX: quoted where it can be, in braces where
 * it has a quote, since JSX strings have no escapes. */
function classValue(classes) {
  if (!classes.includes('"')) return `"${classes}"`;
  if (!classes.includes("'")) return `'${classes}'`;
  return `{${JSON.stringify(classes)}}`;
}

/** Whether it is a component, and not an element of the page. */
const isComponent = (name) =>
  name.type !== "JSXIdentifier" || /^[A-Z]/.test(name.name);
const called = (name) =>
  name.type === "JSXMemberExpression"
    ? `${called(name.object)}.${called(name.property)}`
    : name.name;

/** Its attribute `name`, and where a new one goes; or why neither. */
function attribute(open, name, passes) {
  const all = open.attributes;
  const named = all.filter(
    (a) => a.type === "JSXAttribute" && a.name.name === name,
  );
  if (named.length > 1) return { refused: `it has its ${name} twice` };
  const spread = all.findLastIndex((a) => a.type === "JSXSpreadAttribute");
  // What is said after the spread is what counts.
  if (spread > all.indexOf(named[0]))
    return {
      refused: `it takes props from elsewhere, which may set its ${name}`,
    };
  if (!named[0] && !passes && isComponent(open.name))
    return {
      refused: `${called(open.name)} is a component, which may take no ${name}`,
    };
  return { attr: named[0] ?? null, after: open.name.end };
}

/** The string an attribute's value is, as its node; null when code makes it. */
function plainValue(value) {
  const e = value?.type === "JSXExpressionContainer" ? value.expression : value;
  if (e?.type === "StringLiteral") return { node: e, value: e.value };
  if (e?.type === "TemplateLiteral" && e.expressions.length === 0)
    return { node: e, value: e.quasis[0].value.cooked };
  return null;
}

function classesEdit(open, classes, edits, passes) {
  if (/[\n\r]/.test(classes)) return "classes are one line";
  const { refused, attr, after } = attribute(open, "className", passes);
  if (refused) return refused;
  if (!attr) {
    edits.push([after, after, ` className=${classValue(classes)}`]);
    return null;
  }
  if (!plainValue(attr.value)) return "its className is worked out by code";
  edits.push([attr.value.start, attr.value.end, classValue(classes)]);
  return null;
}

/** `classes` with each swap made: what it owns goes, and its value takes the
 * first of the places. A class of a variant (`md:`) is nobody's. */
export function swapped(classes, swaps) {
  let all = classes.split(/\s+/).filter(Boolean);
  for (const { owns, value } of swaps) {
    const mine = (c) => !c.includes(":") && owns(c);
    const at = all.findIndex(mine);
    all = all.filter((c) => !mine(c));
    if (value) all.splice(at < 0 ? all.length : at, 0, value);
  }
  return all.join(" ");
}

const MERGES = new Set(["cn", "clsx", "cx", "twMerge"]);

function swapEdit(open, swaps, edits, passes) {
  const { refused, attr } = attribute(open, "className", passes);
  if (refused) return refused;
  const plain = attr && plainValue(attr.value);
  if (!attr || plain)
    return classesEdit(open, swapped(plain?.value ?? "", swaps), edits, passes);
  const call = attr.value.expression;
  if (call?.type !== "CallExpression" || !MERGES.has(call.callee.name))
    return "its className is worked out by code";
  // What it owns goes from each string; the new ones come last, to win.
  const gone = swaps.map((s) => ({ ...s, value: null }));
  for (const a of call.arguments) {
    if (a.type !== "StringLiteral") continue;
    const now = swapped(a.value, gone);
    if (now !== a.value.split(/\s+/).filter(Boolean).join(" "))
      edits.push([a.start, a.end, JSON.stringify(now)]);
  }
  const added = swaps.flatMap((s) => s.value ?? []).join(" ");
  const last = call.arguments.at(-1);
  const end = last?.end ?? call.end - 1;
  if (added)
    edits.push([end, end, `${last ? ", " : ""}${JSON.stringify(added)}`]);
  return null;
}

/** A value of `style` as it is written: a number for pixels. */
const styleValue = (v) =>
  /^-?\d+(\.\d+)?(px)?$/.test(v)
    ? String(Number.parseFloat(v))
    : JSON.stringify(v);

function styleEdit(open, style, edits, passes) {
  const { refused, attr, after } = attribute(open, "style", passes);
  if (refused) return refused;
  const set = Object.entries(style).filter(([, v]) => v != null);
  const written = set.map(([k, v]) => `${k}: ${styleValue(v)}`);
  if (!attr) {
    if (set.length)
      edits.push([after, after, ` style={{ ${written.join(", ")} }}`]);
    return null;
  }
  const object = attr.value?.expression;
  if (object?.type !== "ObjectExpression")
    return "its style is worked out by code";
  const props = object.properties;
  const spread = props.findLastIndex((p) => p.type === "SpreadElement");
  const nameOf = (p) => (p.computed ? null : (p.key?.name ?? p.key?.value));
  const gone = new Set();
  const added = [];
  for (const [k, v] of Object.entries(style)) {
    const i = props.findLastIndex((p) => nameOf(p) === k);
    if (i < 0 || i < spread) {
      if (v != null) added.push(`${k}: ${styleValue(v)}`);
      else if (i >= 0) return "its style takes values from elsewhere";
    } else if (v == null) gone.add(i);
    else edits.push([props[i].start, props[i].end, `${k}: ${styleValue(v)}`]);
  }
  if (gone.size === props.length && !added.length) {
    // The space before it goes too.
    edits.push([attr.start - 1, attr.end, ""]);
    return null;
  }
  // The properties that stay, and the commas between them.
  const stay = props.map((_, i) => i).filter((i) => !gone.has(i));
  // Those beside each other go as one: the replacements may not overlap.
  for (const i of gone) {
    if (gone.has(i - 1)) continue;
    let last = i;
    while (gone.has(last + 1)) last++;
    const next = props[last + 1];
    if (next) edits.push([props[i].start, next.start, ""]);
    else if (stay.length)
      edits.push([props[stay.at(-1)].end, props[last].end, ""]);
  }
  if (added.length) {
    const last = props[stay.at(-1)];
    if (last) edits.push([last.end, last.end, `, ${added.join(", ")}`]);
    else edits.push([object.start, object.end, `{ ${added.join(", ")} }`]);
  }
  return null;
}

/** Whitespace as a page shows it: runs of it are one space. */
const shown = (s) => s.replace(/\s+/g, " ").trim();

function textEdit(element, text, was, edits) {
  if (/[\n\r]/.test(text)) return "the new text is more than one line";
  // Its own words: beside other elements too, when they are one piece.
  const said = element.children.filter(
    (c) =>
      (c.type === "JSXText" && c.value.trim()) ||
      (c.type === "JSXExpressionContainer" && plainValue(c)),
  );
  const same = (value) => was == null || shown(value) === shown(was);
  const code = element.children.some(
    (c) => c.type === "JSXExpressionContainer" && !plainValue(c),
  );
  // Next to what code says, only the words shown tell which are meant.
  if (said.length === 1 && !(code && was == null)) {
    const [c] = said;
    const quoted = c.type === "JSXExpressionContainer";
    if (!same(quoted ? plainValue(c).value : c.value))
      return "its text in the source is not what the page shows";
    if (quoted) {
      edits.push([c.start, c.end, `{${JSON.stringify(text)}}`]);
      return null;
    }
    const raw = c.extra?.raw ?? c.value;
    const lead = raw.match(/^\s*/)[0];
    const trail = raw.slice(lead.length).match(/\s*$/)[0];
    edits.push([c.start, c.end, lead + jsxText(text) + trail]);
    return null;
  }
  // A component may be given its words as a prop: the one that says them.
  const open = element.openingElement;
  if (was != null && isComponent(open.name)) {
    const says = open.attributes.filter((a) => {
      const plain = a.type === "JSXAttribute" && plainValue(a.value);
      return plain && shown(plain.value) === shown(was);
    });
    if (says.length === 1) {
      edits.push([says[0].value.start, says[0].value.end, classValue(text)]);
      return null;
    }
  }
  if (code) return "its text is worked out by code";
  if (said.length > 1) return "its text is in more than one piece";
  if (element.children.some((c) => c.type !== "JSXText"))
    return "it holds other elements: point at the text itself";
  if (open.selfClosing || !same("")) return "it has no text of its own";
  edits.push([open.end, element.closingElement.start, jsxText(text)]);
  return null;
}

/** Text as JSX has it. What JSX reads as code goes in as a string; a bare &
 * is text, but one that reads as an entity would change it. */
const jsxText = (text) =>
  /[<>{}]/.test(text)
    ? `{${JSON.stringify(text)}}`
    : text.replace(/&(?=[#\w]+;)/g, "&amp;");

// ---- Structure: elements added, copied, grouped and taken away ----

const written = ({ tag, classes, text }) =>
  `<${tag}${tag === "button" ? ' type="button"' : ""}${classes && ` className="${classes}"`}>${text}</${tag}>`;

const FUNCTIONS = new Set([
  "ArrowFunctionExpression",
  "FunctionExpression",
  "FunctionDeclaration",
  "ObjectMethod",
  "ClassMethod",
]);

/**
 * What stands among other elements for the one found: itself, or the
 * `{open && …}` that shows it at times. Or why it does not.
 */
function unit({ element, within }) {
  let node = element;
  for (let i = within.length - 1; i >= 0; i--) {
    const parent = within[i];
    if (parent.type === "JSXElement" || parent.type === "JSXFragment")
      return { node, holder: parent };
    const shows =
      (parent.type === "LogicalExpression" &&
        parent.operator === "&&" &&
        parent.right === node) ||
      parent.type === "JSXExpressionContainer";
    if (!shows) {
      // Out of the function that gives it, to see what that is for.
      let j = i;
      while (
        /^(ReturnStatement|BlockStatement|LogicalExpression)$/.test(
          within[j]?.type,
        )
      )
        j--;
      const call = within[j - 1];
      if (
        FUNCTIONS.has(within[j]?.type) &&
        call?.type === "CallExpression" &&
        /^(map|flatMap)$/.test(call.callee.property?.name)
      )
        return {
          refused:
            "it is a row of a list: which there are, and in what order, comes from its data",
        };
      return parent.type === "ConditionalExpression"
        ? { refused: "the code shows it or another in its place" }
        : {
            refused:
              "it is a value of the component's code, not one element among others: group it, or point at what holds it",
          };
    }
    node = parent;
  }
  return { refused: "nothing holds it" };
}

/**
 * Change what the element at the mark is made of, or where it stands.
 *
 * - `duplicate`: a copy right after it.
 * - `remove`: it goes, with the line it stood on.
 * - `group`: it goes into a box of its own (a `div`), to style and move
 *   together.
 * - `insert`: a new piece (`PIECES`, or `jsx` copied from elsewhere) `after`
 *   it, or `inside` it as its last.
 * - `move`: it goes `before` or `after` the element at `to`, or `inside` it.
 *
 * What is copied stays where its component's code can still read it: a copy
 * next to the element, a move within the same function, and a paste only of
 * plain elements whose components the file has.
 *
 * @param {string} source the file's text
 * @param {string} at the mark, as for `change`
 * @param {{ kind: "duplicate" | "remove" | "group" } |
 *   { kind: "insert", where: "after" | "inside", piece?: string, jsx?: string } |
 *   { kind: "move", to: string, where: "before" | "after" | "inside" }} op
 * @returns {{ text: string, edits: [number, number, string][], at: string | null } | { refused: string }}
 *   `at` is the mark of what is to be picked next: the element, or the new one.
 */
export function shape(source, at, op) {
  const read = locate(source, at);
  if ("refused" in read) return read;
  const { tree, element } = read;
  const among = unit(read);
  /** With the edits made, `put` having what is picked next `by` into it. */
  const give = (edits, start, by) => {
    const out = done(source, edits);
    if (start == null) return { ...out, at: null };
    // Where that edit is, after those before it.
    const before = edits
      .filter(([s]) => s < start)
      .reduce((n, [s, e, put]) => n + put.length - (e - s), 0);
    return { ...out, at: markOf(out.text, start + before + by, at) };
  };
  switch (op.kind) {
    case "duplicate": {
      if (among.refused) return among;
      const { start, end } = among.node;
      const indent = lineIndent(source, start);
      const gap = indent == null ? " " : `\n${indent}`;
      const copy = source.slice(start, end);
      return give(
        [[end, end, gap + copy]],
        end,
        gap.length + element.start - start,
      );
    }
    case "remove": {
      if (among.refused) return among;
      const [start, end] = wholeLines(source, among.node.start, among.node.end);
      return give([[start, end, ""]], null);
    }
    case "group": {
      const indent = lineIndent(source, element.start);
      const own = source.slice(element.start, element.end);
      const put =
        indent == null
          ? `<div>${own}</div>`
          : `<div>\n${indent}  ${shift(own, "  ")}\n${indent}</div>`;
      return give([[element.start, element.end, put]], element.start, 0);
    }
    case "insert": {
      const known = PIECES[op.piece ?? ""];
      const piece = op.jsx ?? (known && written(known));
      if (!piece) return { refused: `there is no piece called ${op.piece}` };
      const why = pastable(tree, piece);
      if (why) return { refused: why };
      const edit = beside(source, op.where, element, among, piece);
      if ("refused" in edit) return edit;
      return give([edit.edit], edit.edit[0], edit.by);
    }
    case "move": {
      if (among.refused) return among;
      const target = locate(source, op.to);
      if ("refused" in target) return target;
      const moved = among.node;
      const to = target.element;
      if (to.start >= moved.start && to.end <= moved.end)
        return { refused: "it cannot go into itself" };
      const home = (within) =>
        within.findLast((n) => FUNCTIONS.has(n.type))?.start;
      // Within one function every name it reads means the same.
      if (home(read.within) !== home(target.within))
        return {
          refused: "it would leave the code it is part of, which it may read",
        };
      const own = source.slice(moved.start, moved.end);
      const edit = beside(source, op.where, to, unit(target), {
        text: own,
        indent: lineIndent(source, moved.start) ?? "",
      });
      if ("refused" in edit) return edit;
      const [start, end] = wholeLines(source, moved.start, moved.end);
      const place = edit.edit[0];
      if (place > start && place < end)
        return { refused: "it is there already" };
      const by = edit.by + element.start - moved.start;
      return give([[start, end, ""], edit.edit], place, by);
    }
    default:
      return { refused: "no such change" };
  }
}

/** The edit that puts `piece` by the element `to`, and how far into what is
 * put it begins. A piece that is moved comes with the indent it had. */
function beside(source, where, to, among, piece) {
  const text = typeof piece === "string" ? piece : piece.text;
  const had = typeof piece === "string" ? "" : piece.indent;
  const fit = (indent) =>
    shift(had ? text.replaceAll(`\n${had}`, "\n") : text, indent);
  if (where === "inside") {
    if (to.openingElement.selfClosing)
      return { refused: "it holds nothing: put it after instead" };
    const close = to.closingElement.start;
    const line = source.lastIndexOf("\n", close - 1) + 1;
    const before = source.slice(line, close);
    if (before.trim() === "") {
      const indent = `${before}  `;
      return {
        edit: [line, line, `${indent}${fit(indent)}\n`],
        by: indent.length,
      };
    }
    return { edit: [close, close, text], by: 0 };
  }
  if (among.refused) return among;
  const { start, end } = among.node;
  const indent = lineIndent(source, start);
  const gap = indent == null ? " " : `\n${indent}`;
  const put = fit(indent ?? "");
  return where === "before"
    ? { edit: [start, start, put + gap], by: 0 }
    : { edit: [end, end, gap + put], by: gap.length };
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

const CODE = "it reads values of its component's code, which are not here";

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
    if (n.type === "JSXSpreadAttribute" || n.type === "JSXSpreadChild") {
      why = CODE;
      return;
    }
    if (n.type === "JSXExpressionContainer") {
      const e = n.expression;
      const plain =
        e.type === "JSXEmptyExpression" ||
        e.type === "StringLiteral" ||
        (e.type === "TemplateLiteral" && e.expressions.length === 0);
      if (!plain) {
        why = CODE;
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

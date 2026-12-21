// Changes to an element where it is written, by its mark: the text between
// its tags, and its `className` when that is a plain string. No parser, and
// nothing else is touched: what cannot be changed safely says why, and goes to
// an agent instead.
//
// Plain JavaScript without imports, for Node and for browsers alike.

/**
 * @param {string} source the file's text
 * @param {string} at the mark: `file:line:column`, line from 1, column from 0
 * @param {{ text?: string, was?: string, classes?: string }} change `was`
 *   is the text the element showed, which the source must say too
 * @returns {{ text: string } | { refused: string }}
 */
export function change(source, at, { text, was, classes }) {
  const place = /:(\d+):(\d+)$/.exec(at);
  if (!place) return { refused: "the mark names no place" };
  const lines = source.split("\n");
  const line = Number(place[1]) - 1;
  if (line >= lines.length)
    return {
      refused: "the file is shorter than the mark says: it changed since",
    };
  const start =
    lines.slice(0, line).reduce((n, l) => n + l.length + 1, 0) +
    Number(place[2]);
  if (source[start] !== "<")
    return {
      refused: "no element begins where the mark says: the file changed since",
    };
  const open = openingTag(source, start);
  if (!open) return { refused: "the element's tag does not end" };
  let out = source;
  // Null is no change, as undefined is: JSON has no undefined.
  if (classes != null) {
    const tag = out.slice(start, open.end);
    const attr = /\sclassName=("([^"]*)"|'([^']*)')/.exec(tag);
    if (/\sclassName=\{/.test(tag))
      return { refused: "its className is worked out by code" };
    if (/[\s{]\.\.\./.test(tag))
      return {
        refused: "it takes props from elsewhere, which may set its className",
      };
    const quoted = JSON.stringify(classes);
    const next = attr
      ? tag.slice(0, attr.index) +
        ` className=${quoted}` +
        tag.slice(attr.index + attr[0].length)
      : tag.replace(/^<([\w.:-]+)/, `<$1 className=${quoted}`);
    out = out.slice(0, start) + next + out.slice(open.end);
    open.end += next.length - tag.length;
  }
  if (text != null) {
    if (open.selfClosing) return { refused: "it has no text of its own" };
    const end = out.indexOf("<", open.end);
    const inside = out.slice(open.end, end);
    if (end < 0 || inside.includes("{") || inside.includes("}"))
      return { refused: "its text is worked out by code" };
    if (out.startsWith("</", end) === false)
      return { refused: "it holds other elements: point at the text itself" };
    if (was != null && inside.trim() !== was.trim())
      return { refused: "its text in the source is not what the page shows" };
    if (/[<>{}]/.test(text))
      return {
        refused: "the new text has <, >, { or }, which JSX reads as code",
      };
    const lead = inside.match(/^\s*/)[0];
    const trail = inside.match(/\s*$/)[0];
    out = out.slice(0, open.end) + lead + text + trail + out.slice(end);
  }
  return { text: out };
}

/** Where the opening tag that begins at `start` ends, past its `>`. */
function openingTag(s, start) {
  let depth = 0;
  for (let i = start + 1; i < s.length; i++) {
    const c = s[i];
    if (c === '"' || c === "'" || c === "`") {
      const close = s.indexOf(c, i + 1);
      if (close < 0) return null;
      i = close;
    } else if (c === "{") depth++;
    else if (c === "}") depth--;
    else if (c === ">" && depth === 0)
      return { end: i + 1, selfClosing: s[i - 1] === "/" };
  }
  return null;
}

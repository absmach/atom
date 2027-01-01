/** Cedar and TOML in the editor: colours, completion, and where in a text a
 * problem is. */

import type { CompletionContext } from "@codemirror/autocomplete";
import { StreamLanguage } from "@codemirror/language";

const words = (text: string) => text.split(" ");
const KEYWORDS = words(
  "entity enum in type action appliesTo namespace permit forbid when unless if then else has like is tags",
);
const TYPES = words(
  "String Long Bool Boolean Set Record Role Entity decimal ipaddr datetime duration",
);
const SPECIAL = words("principal resource context");
const ANNOTATIONS = words(
  "tenant principal unique length default includes indexes materialize global soft_delete table column through type pattern search grant grants login id as always never actions",
);

function word(w: string) {
  if (KEYWORDS.includes(w)) return "keyword";
  if (w === "true" || w === "false") return "bool";
  if (SPECIAL.includes(w)) return "string-2";
  return TYPES.includes(w) || /^[A-Z]/.test(w) ? "typeName" : null;
}

/** Cedar: schemas, policies and properties. */
export const cedar = StreamLanguage.define({
  token(stream) {
    if (stream.eatSpace()) return null;
    if (stream.match("//")) {
      stream.skipToEnd();
      return "comment";
    }
    if (stream.match(/^"(?:[^"\\]|\\.)*"?/)) return "string";
    if (stream.match(/^@\w+/)) return "meta";
    if (stream.match(/^\d[\d.]*/)) return "number";
    const w = stream.match(/^\w+/);
    if (w && w !== true) return word(w[0]);
    if (stream.match(/^[=!<>&|]+/)) return "operator";
    stream.next();
    return null;
  },
  languageData: { commentTokens: { line: "//" } },
});

/** TOML: the test cases and settings. */
export const toml = StreamLanguage.define({
  token(stream) {
    const first = stream.sol() || !stream.string.slice(0, stream.pos).trim();
    if (stream.eatSpace()) return null;
    if (stream.match("#")) {
      stream.skipToEnd();
      return "comment";
    }
    if (first && stream.match(/^\[+[^\]]*\]*/)) return "keyword";
    if (stream.match(/^"(?:[^"\\]|\\.)*"?/)) return "string";
    if (stream.match(/^\d[\d.]*/)) return "number";
    const w = stream.match(/^[\w-]+/);
    if (w && w !== true) {
      if (first) return "propertyName";
      return w[0] === "true" || w[0] === "false" ? "bool" : null;
    }
    stream.next();
    return null;
  },
  languageData: { commentTokens: { line: "#" } },
});

/** Whether the end of `line` is in a comment or a string. */
export function quoted(line: string) {
  const bare = line.replace(/"(?:[^"\\]|\\.)*"/g, "");
  return bare.includes('"') || bare.includes("//");
}

/** Completes Cedar's words, Proton's annotations after `@`, and `names`, what
 * the project calls its models, fields and roles. */
export function completer(names: string[]) {
  const of = (type: string, labels: string[]) =>
    labels.map((label) => ({ label, type }));
  const annotations = of("property", ANNOTATIONS);
  const all = [
    ...of("variable", names),
    ...of("keyword", [...KEYWORDS, ...SPECIAL]),
    ...of("type", TYPES),
  ];
  return (context: CompletionContext) => {
    const w = context.matchBefore(/@?\w*/);
    if (!w || (w.from === w.to && !context.explicit)) return null;
    const line = context.state.doc.lineAt(context.pos);
    if (quoted(line.text.slice(0, w.from - line.from))) return null;
    const at = w.text.startsWith("@");
    return {
      from: at ? w.from + 1 : w.from,
      options: at ? annotations : all,
      validFor: /^\w*$/,
    };
  };
}

const CALLS = words(
  "get list hold create update delete addMember removeMember",
);

/** Completes `db.` in the code of an operation: a model, then what to do with
 * it. The rest is for an editor with TypeScript in it. */
export function calls(models: string[]) {
  return (context: CompletionContext) => {
    const w = context.matchBefore(/\bdb\.(\w+\.)?\w*/);
    if (!w) return null;
    const dot = w.text.lastIndexOf(".");
    const model = dot > 2;
    return {
      from: w.from + dot + 1,
      options: (model ? CALLS : models).map((label) => ({
        label,
        type: model ? "method" : "class",
      })),
      validFor: /^\w*$/,
    };
  };
}

export type Range = { from: number; to: number };

/** `text` with its comments and strings blanked, so that a word in one is
 * not taken for a declaration. */
const bare = (text: string) =>
  text.replace(/\/\/[^\n]*|"(?:[^"\\\n]|\\.)*"/g, (m) => " ".repeat(m.length));

/** Where `path` is in `text`: `Order.total`, `model.Order.fields.total`,
 * `schema/access.cedar policy 3`, `line 12, column 5`, `export reserve`, or in
 * `proton.toml` `operations."Item.reserve"` and `settings.APP_MOST`. */
export function place(text: string, path: string): Range | null {
  const line = /\bline (\d+)(?:, column (\d+))?/.exec(path);
  if (line) {
    const lines = text.split("\n");
    const n = Math.min(Number(line[1]), lines.length) - 1;
    const from = lines.slice(0, n).join("\n").length + (n > 0 ? 1 : 0);
    const to = from + lines[n].length;
    if (!line[2]) return { from, to };
    const at = Math.min(from + Number(line[2]) - 1, to);
    const word = /^[\w$]+/.exec(text.slice(at, to))?.[0].length;
    return { from: at, to: word ? at + word : to };
  }
  const name =
    /^(?:(export)|operations|functions|jobs|hooks|settings)[ .]"?([\w.$]+)"?$/.exec(
      path,
    );
  if (name) {
    const after = name[1] ? "\\bexport\\b[^=({]*?\\b" : "^[^#\\n]*?\\b";
    const it = new RegExp(
      `${after}(${name[2].replace(/[.$]/g, "\\$&")})\\b`,
      "dm",
    );
    const at = it.exec(text)?.indices?.[1];
    return at ? { from: at[0], to: at[1] } : null;
  }
  const code = bare(text);
  const policy = /\bpolicy (\d+)/.exec(path);
  if (policy) {
    const all = [...code.matchAll(/\b(?:permit|forbid)\s*\(/g)];
    const it = all[Number(policy[1]) - 1];
    if (!it) return null;
    const end = code.indexOf(";", it.index);
    return { from: it.index, to: end < 0 ? text.length : end + 1 };
  }
  const names = path.match(/\w+/g) ?? [];
  for (const [i, name] of names.entries()) {
    const entity = new RegExp(`\\bentity\\s+(?:\\w+\\s*,\\s*)*(${name})\\b`);
    const found = entity.exec(code);
    if (!found) continue;
    const from = found.index + found[0].length - name.length;
    const rest = code.slice(from);
    const body = rest.slice(0, /\bentity\b/.exec(rest)?.index);
    for (const field of names.slice(i + 1).toReversed()) {
      const f = new RegExp(`\\b${field}\\s*\\??\\s*:`).exec(body);
      if (f) {
        const at = from + f.index;
        return { from: at, to: at + field.length };
      }
    }
    return { from, to: from + name.length };
  }
  return null;
}

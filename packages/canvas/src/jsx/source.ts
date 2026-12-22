/**
 * An app of React written in JSX, as the canvas's `Source`: changes are made
 * in the files' own text, where the page's places (`src/app.tsx:12:4`) say.
 * Its look is Tailwind's classes, or the `style` prop.
 */

import type { Mark } from "../protocol";
import type {
  Can,
  Excerpt,
  Intent,
  Kept,
  Refused,
  Source,
  Target,
  Written,
} from "../source";
import type * as Edit from "./edit";
import { asClasses } from "./tailwind";

/** The file changed since it was read: `write` says so with this. */
export class Stale extends Error {}

/** Who keeps the files. */
export interface Files {
  /** All that the file of a place says. */
  read(at: string): Promise<{ text: string }>;
  /** Write it, while it still says `before`; `Stale` when it does not. */
  write(change: { at: string; before: string; after: string }): Promise<Kept>;
  undo(): Promise<Kept>;
  redo(): Promise<Kept>;
}

export type Styling = "classes" | "style";

type Lib = typeof Edit;
type Out =
  | { text: string; edits: Edit.Edits; at?: string | null }
  | Edit.Refused;

const NOWHERE = "the page does not say where it is written";
const fileOf = (at: string) => at.replace(/:\d+:\d+$/, "");
/** The parser comes with the first element that is picked. */
const library = (): Promise<Lib> => import("./edit.js");

export class JsxSource implements Source {
  #files: Files;
  #styling: Styling;
  /** What each file said when an element was picked. */
  #known = new WeakMap<Target, Map<string, Promise<string>>>();
  /** What this wrote: from the text it was to the text it is. */
  #wrote = new Map<string, string>();

  constructor(files: Files, styling: Styling) {
    this.#files = files;
    this.#styling = styling;
  }

  undo() {
    return this.#files.undo();
  }

  redo() {
    return this.#files.redo();
  }

  /** The file a place is in, as it was when the element was picked. */
  #read(target: Target, at: string) {
    const files = this.#known.get(target) ?? new Map();
    this.#known.set(target, files);
    const file = fileOf(at);
    let text: Promise<string> | undefined = files.get(file);
    if (!text) {
      text = this.#files.read(at).then((s) => s.text);
      // Refused later, by whoever needs it.
      text.catch(() => {});
      files.set(file, text);
    }
    return text;
  }

  /** The places to try, from its own out: those that only give it its words
   * are of use for these alone. */
  #places(marks: Mark[], kind: Intent["kind"]) {
    return kind === "words" ? marks : marks.filter((m) => m.whole);
  }

  /** The change of one file that does it at a place. */
  #make(lib: Lib, source: string, { at, passes }: Mark, intent: Intent): Out {
    switch (intent.kind) {
      case "words":
        return lib.change(source, at, { text: intent.text, was: intent.was });
      case "classes":
        return lib.change(source, at, { classes: intent.classes, passes });
      case "look":
        return lib.change(source, at, {
          ...(this.#styling === "classes"
            ? { swap: asClasses(intent.look) }
            : { style: intent.look }),
          passes,
        });
      case "paste":
        return lib.shape(source, at, {
          kind: "insert",
          where: "after",
          jsx: intent.copied,
        });
      case "move": {
        const refused = "it is written in another file";
        return first(
          intent.to
            .filter((m) => m.whole && fileOf(m.at) === fileOf(at))
            .map(
              (m) => () =>
                lib.shape(source, at, {
                  kind: "move",
                  to: m.at,
                  where: intent.where,
                }),
            ),
          refused,
        );
      }
      default:
        return lib.shape(source, at, intent);
    }
  }

  async learn(target: Target, words: string | null) {
    const lib = await library();
    /** Asked as it will be when it is done. */
    const why = async (intent: Intent) => {
      let no: string | null = null;
      for (const m of this.#places(target.marks, intent.kind)) {
        const out = this.#make(lib, await this.#read(target, m.at), m, intent);
        if (!("refused" in out)) return null;
        no ??= out.refused;
      }
      return no ?? NOWHERE;
    };
    const can: Can = {
      words:
        words == null
          ? "it has no words of its own"
          : await why({ kind: "words", text: `${words}.`, was: words }),
      look: await why({ kind: "look", look: { padding: "1px" } }),
      classes: await why({ kind: "classes", classes: "a" }),
      duplicate: await why({ kind: "duplicate" }),
      remove: await why({ kind: "remove" }),
      group: await why({ kind: "group" }),
      after: await why({ kind: "insert", where: "after", piece: "text" }),
      inside: await why({ kind: "insert", where: "inside", piece: "text" }),
    };
    return { can, excerpt: await this.#excerpt(target) };
  }

  async #excerpt(target: Target): Promise<Excerpt | null> {
    const m = target.marks.find((m) => m.whole);
    if (!m) return null;
    const line = Number(/:(\d+):\d+$/.exec(m.at)?.[1]);
    const lines = (await this.#read(target, m.at)).split("\n");
    return {
      title: `${fileOf(m.at)}:${line}`,
      lines: lines.slice(Math.max(0, line - 2), line + 3),
    };
  }

  async copy(target: Target) {
    const lib = await library();
    let no: Refused | null = null;
    for (const m of this.#places(target.marks, "duplicate")) {
      const out = lib.copy(await this.#read(target, m.at), m.at);
      if (!("refused" in out)) return out;
      no ??= out;
    }
    return no ?? { refused: NOWHERE };
  }

  /** At the first of its places that takes it. */
  async edit(
    target: Target,
    intent: Intent,
  ): Promise<Written | Refused | null> {
    const lib = await library();
    let no: Refused | null = null;
    for (const m of this.#places(target.marks, intent.kind)) {
      for (let tries = 2; ; tries--) {
        const { text: before } = await this.#files.read(m.at);
        if (!(await this.#same(lib, target, m.at, before)))
          return {
            refused: "the element changed since it was picked: pick it again",
          };
        const out = this.#make(lib, before, m, intent);
        if ("refused" in out) {
          no ??= out;
          break;
        }
        if (out.text === before) return null;
        let kept: Kept;
        try {
          kept = await this.#files.write({ at: m.at, before, after: out.text });
        } catch (e) {
          if (e instanceof Stale && tries > 1) continue;
          throw e;
        }
        this.#remember(before, out.text);
        return {
          ...kept,
          at: out.at === undefined ? m.at : out.at,
          // As classes, the page has them only once they are written.
          tried: intent.kind !== "look" || this.#styling === "style",
          forward: (marks) =>
            marks.flatMap((other) => {
              if (fileOf(other.at) !== fileOf(m.at)) return [other];
              const at = lib.remap(before, out.edits, other.at);
              return at ? [{ ...other, at }] : [];
            }),
        };
      }
    }
    return no ?? { refused: NOWHERE };
  }

  /** Whether the place still has what it had when the element was picked, but
   * for what was written here since. The rest of the file may have changed, as
   * by an agent. */
  async #same(lib: Lib, target: Target, at: string, now: string) {
    let then = await this.#read(target, at);
    for (let i = 0; then !== now && i < this.#wrote.size; i++) {
      const next = this.#wrote.get(then);
      if (next === undefined) break;
      then = next;
    }
    if (then === now) return true;
    const [a, b] = [lib.copy(now, at), lib.copy(then, at)];
    return "text" in a && "text" in b && a.text === b.text;
  }

  #remember(before: string, after: string) {
    this.#wrote.delete(before);
    this.#wrote.set(before, after);
    const [oldest] = this.#wrote.keys();
    if (this.#wrote.size > 50) this.#wrote.delete(oldest);
  }
}

/** The first that is not refused, or why the first was. */
function first(all: (() => Out)[], refused: string): Out {
  let no: Out | null = null;
  for (const make of all) {
    const out = make();
    if (!("refused" in out)) return out;
    no ??= out;
  }
  return no ?? { refused };
}

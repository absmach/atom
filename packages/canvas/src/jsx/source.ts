/**
 * An app of React written in JSX, as the canvas's `Source`: changes are made
 * in the files' own text, where the page's places (`src/app.tsx:12:4`) say.
 * Its look is Tailwind's classes, or the `style` prop.
 */

import type { Draft, Drafted, Mark } from "../protocol";
import type {
  Can,
  Excerpt,
  Intent,
  Kept,
  Refused,
  Source,
  Target,
  Change as Wanted,
  Written,
} from "../source";
import type * as Edit from "./edit";
import { asClasses } from "./tailwind";

/** The file changed since it was read: `write` says so with this. */
export class Stale extends Error {}

/** What the file of a place says after a change, and what it said before. */
export type FileChange = { at: string; before: string; after: string };

/** Who keeps the files. */
export interface Files {
  /** All that the file of a place says. */
  read(at: string): Promise<{ text: string }>;
  /** Write all of them or none, while each file still says what the first of
   * its changes has as `before`; `Stale` when one does not. Each is a step to
   * undo. `drafts` are what a page can show for them until then, if it can. */
  write(
    changes: FileChange[],
    drafts?: Omit<Draft, "id">[] | null,
  ): Promise<Kept>;
  /** Write values of the theme's variables, by name. */
  theme?(values: Record<string, string>): Promise<Kept>;
  undo(): Promise<Kept>;
  redo(): Promise<Kept>;
}

/** A change of a file that said `before`, and the version it gave. */
type Step = { before: string; edits: Edit.Edits; version: string };

/** The versions are of a file with elements: a stylesheet has none. */
type Change = { file: string; versions?: [string, string] };

export type Styling = "classes" | "style";

type Lib = typeof Edit;
type Made = {
  text: string;
  edits: Edit.Edits;
  at?: string | null;
  /** The place it was moved to, as the page has it. */
  to?: Mark;
};
type Out = Made | Edit.Refused;

const NOWHERE = "the page does not say where it is written";
const CHANGED = "the element changed since it was picked: pick it again";
const UNTOLD =
  "the page does not say which text of its file it shows, so it cannot be changed safely by hand";
const lost = (m: Mark) => (m.version === undefined ? UNTOLD : CHANGED);
const ELSEWHERE = "where it was dropped changed meanwhile: drop it again";
/** How many texts of files are kept, and changes between them. */
const KEPT = 50;
export const fileOf = (at: string) => at.replace(/:\d+:\d+$/, "");

export class JsxSource implements Source {
  #files: Files;
  #styling: Styling;
  #lib: Lib | null = null;
  /** What files said, by version, to tell whether a place still has what it
   * had. */
  #texts = new Map<string, string>();
  /** What this wrote, by the version it was made in; and the same taken back,
   * by the version it gave. */
  #wrote = new Map<string, Step>();
  #back = new Map<string, Step>();
  /** The version that each file was last left in here, and those before and
   * after each change, to undo and to do again. */
  #left = new Map<string, string>();
  #past: Change[] = [];
  #future: Change[] = [];

  constructor(files: Files, styling: Styling) {
    this.#files = files;
    this.#styling = styling;
  }

  /** The parser comes with the first element that is picked. */
  async #library() {
    this.#lib ??= await import("./edit.js");
    return this.#lib;
  }

  async theme(values: Record<string, string>) {
    if (!this.#files.theme) throw new Error("the theme is not changed here");
    const kept = await this.#files.theme(values);
    this.#past.push({ file: kept.file });
    this.#future = [];
    return kept;
  }

  async undo() {
    const kept = await this.#files.undo();
    this.#step(this.#past, this.#future, 0);
    return kept;
  }

  async redo() {
    const kept = await this.#files.redo();
    this.#step(this.#future, this.#past, 1);
    return kept;
  }

  #step(from: Change[], to: Change[], which: 0 | 1) {
    const change = from.pop();
    // One made before this page was loaded: it may be of any file.
    if (!change) return this.#left.clear();
    to.push(change);
    if (change.versions) this.#left.set(change.file, change.versions[which]);
  }

  left(was: Mark[], now: Mark[]) {
    return now.every(({ at, version }) => {
      const file = fileOf(at);
      return (
        version === this.#left.get(file) ||
        was.some((m) => fileOf(m.at) === file && m.version === version)
      );
    });
  }

  /** What the file of a place says now. */
  async #read(lib: Lib, at: string) {
    const { text } = await this.#files.read(at);
    keep(this.#texts, lib.versionOf(text), text);
    return text;
  }

  /**
   * The mark as it is in `now`, what its file says now; null when what is
   * there may be another element. A place alone does not tell: an agent, or
   * the person in an editor, may have put something else there since the page
   * was drawn. So a mark is of one text of the file, and is followed from it
   * through what was written here. Past that, only the same source at the same
   * place is the same element. Of a mark that does not say its text, nothing
   * is known.
   */
  #place(lib: Lib, mark: Mark, now: string): Mark | null {
    const version = lib.versionOf(now);
    if (mark.version === undefined) return null;
    const follow = (steps: Map<string, Step>) => {
      let { at, version: then = "" } = mark;
      for (let i = 0; then !== version && i < KEPT; i++) {
        const step = steps.get(then);
        if (!step) break;
        const to = lib.remap(step.before, step.edits, at);
        if (!to) return null;
        [at, then] = [to, step.version];
      }
      return { at, then };
    };
    const undone = follow(this.#back);
    const found = undone?.then === version ? undone : follow(this.#wrote);
    if (!found) return null;
    const { at, then } = found;
    if (then !== version) {
      const text = this.#texts.get(then);
      if (text === undefined) return null;
      const [a, b] = [lib.copy(now, at), lib.copy(text, at)];
      if (!("text" in a && "text" in b && a.text === b.text)) return null;
    }
    return { ...mark, at, version };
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
            ? { swap: asClasses(intent.look, intent.colours) }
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
        const to = intent.to
          .filter((m) => m.whole && fileOf(m.at) === fileOf(at))
          .map((m) => ({ m: this.#place(lib, m, source), no: m }));
        return first(
          to.map(
            ({ m, no }) =>
              () =>
                m
                  ? {
                      ...lib.shape(source, at, {
                        kind: "move",
                        to: m.at,
                        where: intent.where,
                      }),
                      to: no,
                    }
                  : { refused: no.version === undefined ? UNTOLD : ELSEWHERE },
          ),
          "it is written in another file",
        );
      }
      default:
        return lib.shape(source, at, intent);
    }
  }

  async learn(target: Target, words: string | null) {
    const lib = await this.#library();
    const { marks } = target;
    const files = new Map<string, Promise<string>>();
    for (const { at } of marks)
      if (!files.has(fileOf(at))) files.set(fileOf(at), this.#read(lib, at));
    const there = await Promise.all(
      marks.map(async (mark) => {
        const text = (await files.get(fileOf(mark.at))) as string;
        return { mark, text, now: this.#place(lib, mark, text) };
      }),
    );
    /** Asked as it will be when it is done. */
    const why = (intent: Intent) => {
      let no: string | null = null;
      const places = this.#places(marks, intent.kind);
      for (const { mark, text, now } of there) {
        if (!places.includes(mark)) continue;
        if (!now) return lost(mark);
        const out = this.#make(lib, text, now, intent);
        if (!("refused" in out)) return null;
        no ??= out.refused;
      }
      return no ?? NOWHERE;
    };
    const can: Can = {
      words:
        words == null
          ? "it has no words of its own"
          : why({ kind: "words", text: `${words}.`, was: words }),
      look: why({ kind: "look", look: { padding: "1px" } }),
      classes: why({ kind: "classes", classes: "a" }),
      duplicate: why({ kind: "duplicate" }),
      remove: why({ kind: "remove" }),
      group: why({ kind: "group" }),
      after: why({ kind: "insert", where: "after", piece: "text" }),
      inside: why({ kind: "insert", where: "inside", piece: "text" }),
    };
    const own = there.find((t) => t.mark.whole);
    return { can, excerpt: own?.now ? excerpt(own.now.at, own.text) : null };
  }

  async copy(target: Target) {
    const lib = await this.#library();
    let no: Refused | null = null;
    for (const m of this.#places(target.marks, "duplicate")) {
      const text = await this.#read(lib, m.at);
      const now = this.#place(lib, m, text);
      if (!now) return { refused: lost(m) };
      const out = lib.copy(text, now.at);
      if (!("refused" in out)) return out;
      no ??= out;
    }
    return no ?? { refused: NOWHERE };
  }

  /** At the first of its places that takes it. Several go into one file, in
   * one write: a step to undo is of one file. */
  async edit(changes: Wanted[]): Promise<Written | Refused | null> {
    const lib = await this.#library();
    const [{ target, intent }] = changes;
    let no: Refused | null = null;
    for (const mark of this.#places(target.marks, intent.kind)) {
      for (let tries = 2; ; tries--) {
        const before = await this.#read(lib, mark.at);
        const m = this.#place(lib, mark, before);
        if (!m) return { refused: lost(mark) };
        const out = this.#all(lib, before, mark, changes);
        if ("refused" in out) {
          no ??= out;
          break;
        }
        if (out.text === before) return null;
        let kept: Kept;
        try {
          kept = await this.#files.write(
            [{ at: m.at, before, after: out.text }],
            out.drafts,
          );
        } catch (e) {
          if (e instanceof Stale && tries > 1) continue;
          throw e;
        }
        const [was, version] = [before, out.text].map(lib.versionOf);
        const file = fileOf(m.at);
        this.#left.set(file, version);
        this.#past.push({ file, versions: [was, version] });
        this.#future = [];
        return {
          ...kept,
          at: out.at,
          // As classes, the page has them only once they are written.
          tried: intent.kind !== "look" || this.#styling === "style",
          forward: (marks) =>
            marks.flatMap((other) => {
              if (fileOf(other.at) !== fileOf(m.at)) return [other];
              if (other.version === version) return [other];
              // Others may have written before this change, and not in it.
              const then = this.#place(lib, other, before);
              return (then && this.#place(lib, then, out.text)) ?? [];
            }),
        };
      }
    }
    return no ?? { refused: NOWHERE };
  }

  /** Places of files as they were, in what these say now. */
  forward(marks: Mark[], texts: Map<string, string>) {
    return marks.flatMap((mark) => {
      const text = texts.get(fileOf(mark.at));
      if (text === undefined || !this.#lib) return [mark];
      return this.#place(this.#lib, mark, text) ?? [];
    });
  }

  /** The last `n` changes were not written after all. */
  drop(n: number) {
    for (const { versions } of this.#past.splice(-n)) {
      if (!versions) continue;
      this.#wrote.delete(versions[0]);
      this.#back.delete(versions[1]);
    }
    this.#left.clear();
  }

  /** What the file of `first` says after all of them, each made in what the
   * ones before left, where the first element is then, and what a page shows
   * for each until it has that. */
  #all(
    lib: Lib,
    before: string,
    first: Mark,
    changes: Wanted[],
  ):
    | { text: string; at: string | null; drafts: Omit<Draft, "id">[] | null }
    | Refused {
    let text = before;
    const drafts: Omit<Draft, "id">[] = [];
    let at: string | null = null;
    for (const [i, { target, intent }] of changes.entries()) {
      const marks = i
        ? this.#places(target.marks, intent.kind).filter(
            (m) => fileOf(m.at) === fileOf(first.at),
          )
        : [first];
      let made: Out = { refused: "they are written in more than one file" };
      let now: Mark | null = null;
      let seen = first;
      // Where it was as they began, then through those before it.
      const place = (m: Mark) => {
        const then = this.#place(lib, m, before);
        return then && this.#place(lib, then, text);
      };
      const wanted =
        intent.kind === "move"
          ? { ...intent, to: intent.to.map((m) => place(m) ?? m) }
          : intent;
      const nth = (m?: Mark) =>
        intent.kind === "move" && wanted.kind === "move" && m
          ? intent.to[wanted.to.indexOf(m)]
          : undefined;
      for (const mark of marks) {
        seen = mark;
        now = place(mark);
        made = now
          ? this.#make(lib, text, now, wanted)
          : { refused: lost(mark) };
        if (!("refused" in made)) break;
      }
      if ("refused" in made || !now) return made as Refused;
      this.#remember(lib, text, made);
      const change = drafted(intent, nth(made.to));
      const { at: where, version } = seen;
      if (change) drafts.push({ at: where, version, change });
      if (at)
        at =
          this.#place(
            lib,
            { ...first, at, version: lib.versionOf(text) },
            made.text,
          )?.at ?? null;
      text = made.text;
      if (!i) at = made.at === undefined ? now.at : made.at;
    }
    const all = drafts.length === changes.length;
    return { text, at, drafts: all ? drafts : null };
  }

  /** Keep a change, to follow places through it and back. */
  #remember(lib: Lib, before: string, { text, edits }: Made) {
    const [was, version] = [before, text].map(lib.versionOf);
    if (was === version) return version;
    keep(this.#wrote, was, { before, edits, version });
    const back = lib.inverse(before, edits);
    keep(this.#back, version, { before: text, edits: back, version: was });
    keep(this.#texts, version, text);
    return version;
  }
}

/** What a page can show of it without the source; `to` is where it goes. */
function drafted(intent: Intent, to?: Mark): Drafted | null {
  switch (intent.kind) {
    case "words":
    case "classes":
      return intent;
    case "look":
      return { kind: "look", look: intent.look };
    case "remove":
      return { kind: "remove" };
    case "move":
      return to
        ? {
            kind: "move",
            to: to.at,
            version: to.version,
            where: intent.where,
          }
        : null;
    default:
      return null;
  }
}

/** Keep the newest of them. */
function keep<T>(all: Map<string, T>, key: string, value: T) {
  all.delete(key);
  all.set(key, value);
  const [oldest] = all.keys();
  if (all.size > KEPT) all.delete(oldest);
}

function excerpt(at: string, text: string): Excerpt {
  const line = Number(/:(\d+):\d+$/.exec(at)?.[1]);
  return {
    title: `${fileOf(at)}:${line}`,
    lines: text.split("\n").slice(Math.max(0, line - 2), line + 3),
  };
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

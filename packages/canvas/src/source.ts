/**
 * What the canvas asks of whoever keeps the app's source. The canvas says what
 * a person wants of an element; how the app is written, where, and in what
 * language, only a `Source` knows: `jsx/source.ts` is one, and a server that
 * keeps drafts of templates can be another.
 *
 * An element is known by its places, as the page tells them (`Mark`): strings
 * that the canvas carries and never reads.
 */

import type { Look } from "./looks";
import type { Draft, Element, Mark, Where } from "./protocol";

/** What can be put beside an element, or in it. */
export const PIECES = ["text", "heading", "button", "box"] as const;
export type Piece = (typeof PIECES)[number];

/** What a person wants of an element. */
export type Intent =
  /** `was` is what the page showed, which the source must say too. */
  | { kind: "words"; text: string; was: string }
  /** `colours` are the variables of the theme that are colours: what the
   * element has may be called by one of them. */
  | { kind: "look"; look: Look; colours?: string[] }
  /** All of its classes, as typed. */
  | { kind: "classes"; classes: string }
  | { kind: "duplicate" }
  | { kind: "remove" }
  /** Put it in a box of its own. */
  | { kind: "group" }
  | { kind: "insert"; piece: Piece; where: "after" | "inside" }
  /** What `copy` gave, after it. */
  | { kind: "paste"; copied: string }
  | { kind: "move"; to: Mark[]; where: Where };

/** Why something cannot be done, for a person: “it is a row of a list”. */
export type Refused = { refused: string };

/** An element that was picked. `marks` are kept true as the source is
 * written; the object stays the same for as long as it is picked. Others
 * write it too: where a mark may be of another element by now, the source
 * refuses. `element` is what the page said of it as it was picked, for a host
 * that keeps more of an element than its place. */
export type Target = { marks: Mark[]; element?: Element };

/** What is wanted of one element. */
export type Change = { target: Target; intent: Intent };

/** Why each cannot be done; null where it can. */
export type Can = {
  words: string | null;
  look: string | null;
  classes: string | null;
  duplicate: string | null;
  remove: string | null;
  group: string | null;
  after: string | null;
  inside: string | null;
};

/** What was written, and how many changes can be undone and done again. */
export type Kept = {
  file: string;
  undoable: number;
  redoable: number;
  /** Where nothing is written yet: all that is to be shown over the pages now,
   * which stay as they were built. Their places stay too. */
  drafts?: Draft[];
  /** Undone or done again: where the element is that it was of, if known;
   * null when it is gone. */
  at?: string | null;
};

export type Written = Kept & {
  /** Where the element is now; null when it is gone. */
  at: string | null;
  /** Whether what the page tried is just what the source says now. If not, it
   * is taken back as the page shows the source. */
  tried: boolean;
  /** Places told from before this change, as they are after it. */
  forward: (marks: Mark[]) => Mark[];
};

/** What waited is written: as one change of the files. */
export type Saved = Kept & {
  forward: Written["forward"];
  /** Of what waited, in its order, what others left no place for. */
  lost?: { why: string; stood: boolean[] };
};

export interface Source {
  /** What can be done to an element that has these `words` of its own, and the
   * piece of source it is written in. */
  learn(
    target: Target,
    words: string | null,
  ): Promise<{ can: Can; excerpt: Excerpt | null }>;
  /** Write it: all of the changes, as one step to undo, or none; there are
   * several where several elements are picked. Null when the source says so
   * already. `at` is where the first element is now. The canvas asks for one
   * step at a time. */
  edit(changes: Change[]): Promise<Written | Refused | null>;
  /** Whether `now`, the places of what the page shows for an element that was
   * at `was`, are in the source just as the last change here left it, with
   * nothing that others wrote. */
  left(was: Mark[], now: Mark[]): boolean;
  /** Its source, to paste after another. */
  copy(target: Target): Promise<{ text: string } | Refused>;
  /** Give variables of the theme other values, by name: one step to undo.
   * Without it, there is no theme to change. */
  theme?(values: Record<string, string>): Promise<Kept>;
  undo(): Promise<Kept>;
  redo(): Promise<Kept>;
  /** For a source that keeps `drafts` only for a while: write all of them now.
   * Null when none wait. The editor asks for it once nothing was changed for
   * a moment. */
  save?(): Promise<Saved | null>;
  /** Whether what `edit` makes of it waits for `save`. Where it does not, all
   * that waits is written before it. */
  waits?(intent: Intent): boolean;
}

/** `title` says where: `src/app.tsx:12`. */
export type Excerpt = { title: string; lines: string[] };

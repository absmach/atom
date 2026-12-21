/** What the board and the page's half say to each other, with `atom:
 * "canvas"`, the version and the token on each message. */

export type Rect = { x: number; y: number; width: number; height: number };

/** An element as a person points at it. */
export type Element = {
  /** `src/pages/items.tsx:12:4`, where it was written; null without marks. */
  at: string | null;
  /** Whether the mark is its own, not one of a parent's. */
  exact: boolean;
  /** What finds it again without a mark. */
  selector: string;
  tag: string;
  /** Whether it holds only text. */
  leaf: boolean;
  text: string;
  classes: string;
  screen: string | null;
  field: string | null;
  rect: Rect;
};

/** Something pinned to an element: a note, a comment. */
export type Pin = {
  key: string;
  tile: string;
  at: string | null;
  selector: string;
  /** What the pin says: its number, or a letter. */
  label: string;
  /** Whether it is done with. */
  done?: boolean;
};

export type ToPage =
  | { type: "hello" }
  | { type: "pick"; on: boolean }
  | { type: "pins"; pins: Pin[] }
  | { type: "show"; at: string | null; selector: string }
  | {
      type: "try";
      key: string;
      at: string | null;
      selector: string;
      text?: string;
      classes?: string;
    }
  | { type: "untry" }
  /** What was tried is in the source now: nothing to put back. */
  | { type: "forget" };

export type FromPage =
  | { type: "ready"; path: string; marks: boolean; version: number }
  | { type: "picked"; element: Element }
  | { type: "rects"; rects: Record<string, Rect | null> }
  | { type: "moved"; path: string }
  | { type: "tried"; key: string; ok: boolean }
  /** A pinch on the page, where the page has it. */
  | { type: "wheel"; x: number; y: number; dy: number; lines: boolean };

export const VERSION = 1;

/** What the board and the page's half say to each other, with `atom:
 * "canvas"`, the version and the token on each message. */

export type Rect = { x: number; y: number; width: number; height: number };

/** A place in the source that an element comes from. */
export type Mark = {
  /** `src/pages/items.tsx:12:4`. */
  at: string;
  /** Which text of the file it is a place in, when the page knows: the file
   * may say something else there by now. */
  version?: string;
  /** The tag or the component written there. */
  name: string;
  /** Whether the element is all that is drawn for it, so that what is done to
   * the element can be done there. */
  whole: boolean;
  /** Whether a component hands on the props it does not know, such as a
   * `style`, to what it draws. */
  passes?: boolean;
  /** The component whose JSX this is written in. */
  by?: string;
};

/** An element near the one picked, to go to by its place in the list. */
export type Layer = {
  depth: number;
  name: string;
  text: string;
  current: boolean;
};

/** An element as a person points at it. */
export type Element = {
  /** Which it is to the page: the same as long as it stays picked. */
  ref: number;
  /** `src/pages/items.tsx:12:4`, where it was written; null without marks. */
  at: string | null;
  /** Whether the mark is its own, not one of a parent's. */
  exact: boolean;
  /** Where it comes from: its own place, then the components that drew it,
   * from the nearest. */
  marks: Mark[];
  /** What finds it again without a mark. */
  selector: string;
  tag: string;
  /** What people call it: the component it is all of, or its tag. */
  name: string;
  text: string;
  /** Its own words, when they are one piece of text: what can be typed over. */
  words: string | null;
  /** What it is called, when it is a picture: it may be another one. */
  picture: string | null;
  classes: string;
  /** How it looks, by property as `CSSStyleDeclaration` names them. */
  look: Record<string, string>;
  /** How many elements of the screen are written at the same place. */
  same: number;
  layers: Layer[];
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
  /** Whether someone, or an agent, is at work on the element: shown about it
   * instead of a pin, on every live screen. */
  working?: boolean;
};

/** Where something is put, next to another element or in it. */
export type Where = "before" | "after" | "inside";

export type Goto = "parent" | "child" | "next" | "previous" | "none" | number;

/** A change that is shown and not written, for a host that keeps a list of
 * them over a build. `id` is the host's; what a draft adds to the page is at
 * the place `#id`, for a later one to change. In a copy, what was written at
 * `at` is at `#id/at`. With the `version` of the place's file it is only on
 * pages that show that text: those that have the next one have it written. */
export type Draft = {
  id: string;
  at: string;
  version?: string;
  change: Drafted;
};

/** As an `Intent` (`source.ts`), with all that a page needs to show it. */
export type Drafted =
  /** Only over what it `was`, where that is said. */
  | { kind: "words"; text: string; was?: string }
  | { kind: "look"; look: Record<string, string | null> }
  | { kind: "classes"; classes: string }
  | { kind: "duplicate" | "remove" | "group" }
  | {
      kind: "insert";
      where: "after" | "inside";
      tag: string;
      classes: string;
      text: string;
    }
  /** A copy of what is at `of`, after it. That is in the element at `root`,
   * which may be of another page: `snapshot` is how it looks there. */
  | { kind: "paste"; of: string; root: string; snapshot: Snapshot }
  /** Another picture; only of the one called `label`, where that is said, of
   * several that are written at one place. */
  | { kind: "picture"; src: string; label?: string }
  | { kind: "move"; to: string; version?: string; where: Where };

/** An element as data (`page/snapshot.js`), with where it is written. */
export type Snapshot = {
  tag: string;
  attributes: Record<string, string>;
  children: (Snapshot | string)[];
  at?: string;
};

export type ToPage =
  /** Take a picture of the page; none stops one that is being taken. */
  | { type: "picture"; id: number | null }
  /** Whose board it is. A page loaded `behind` a picture, or the page it is to
   * replace, says when it is `drawn`: `parts` is how many elements that had. */
  | { type: "hello"; behind?: { parts?: number; scroll?: [number, number] } }
  | { type: "pick"; on: boolean }
  | { type: "pins"; pins: Pin[] }
  | { type: "show"; at: string | null; selector: string }
  /** Elements are picked and changed by hand; `zoom` is the board's, so that
   * handles keep their size, and `grid` how far apart the lines are that what
   * is moved or sized keeps to, or none. `free`: a drag moves to anywhere,
   * and Alt in between others; otherwise it is the other way round. */
  | {
      type: "edit";
      on: boolean;
      zoom: number;
      grid?: number;
      free?: boolean;
    }
  /** The pointer over the page, in its own pixels. */
  | {
      type: "point";
      kind: "move" | "down" | "up" | "double" | "leave" | "cancel";
      x: number;
      y: number;
      alt?: boolean;
      /** What is moved keeps to no line and no grid. */
      loose?: boolean;
      /** Pick it too, or no longer, with what is picked already. */
      add?: boolean;
    }
  | { type: "scroll"; x: number; y: number; dx: number; dy: number }
  | { type: "goto"; to: Goto }
  /** Pick the element written at a place, or the one the selector finds. */
  | { type: "find"; at: string | null; selector?: string }
  /** Type over the picked element's words. */
  | { type: "type" }
  /** Be done with typing, and keep it. */
  | { type: "typed" }
  /** Show a change to an element before it is written. */
  | {
      type: "try";
      key: string;
      at: string | null;
      selector: string;
      text?: string;
      classes?: string;
      /** By property; null takes one away. */
      style?: Record<string, string | null>;
    }
  | { type: "untry" }
  /** What was tried is in the source now: nothing to put back. */
  | { type: "forget" }
  /** Show the whole page with other values of its theme's variables, before
   * they are written: all that are tried now. Others go back. */
  | { type: "theme"; values: Record<string, string> }
  /** Of these, what was tried is in the source: nothing to put back. */
  | { type: "themed"; names: string[] }
  /** Show these over the page, in this order, and no others. */
  | { type: "drafts"; drafts: Draft[] }
  /** Tell how the element at `at` looks without them. */
  | { type: "snapshot"; id: number; at: string }
  /** The source is about to change. */
  | { type: "writing" }
  /** It did not, after all. */
  | { type: "unwritten" }
  /** It has: say when the page shows it, and pick what is at `at`; nothing
   * for null, and what is picked already without it. `also` are the places of
   * the others picked with it. What was tried goes, or stays where the source
   * says the same. `drafted`, it lies on the page already, and no source
   * changed. */
  | {
      type: "written";
      at?: string | null;
      also?: string[];
      keep: boolean;
      drafted?: boolean;
    };

export type FromPage =
  | {
      type: "ready";
      path: string;
      marks: boolean;
      version: number;
      /** The theme's colours, by the names of its variables. */
      colours: Record<string, string>;
    }
  | { type: "picked"; element: Element }
  | { type: "rects"; rects: Record<string, Rect | null> }
  | { type: "moved"; path: string }
  | { type: "tried"; key: string; ok: boolean }
  /** What is picked for a change, or nothing. Its places are those before
   * what was just written, when the page is `behind`. `also` are the others
   * picked with it, in the page's order, `nth` of them before it. */
  | {
      type: "selected";
      element: Element | null;
      also?: Element[];
      nth?: number;
      behind?: boolean;
    }
  /** Where the picked element is now, as the page scrolls or changes. */
  | { type: "box"; rect: Rect | null }
  | { type: "cursor"; cursor: string }
  /** Done by hand to the picked element. */
  | { type: "resized"; style: Record<string, string> }
  | { type: "dropped"; marks: Mark[]; where: Where; behind?: boolean }
  | { type: "retyped"; text: string; was: string }
  | { type: "typing"; on: boolean }
  /** Which drafts have nothing here to be shown on. */
  | { type: "drafted"; missing: string[] }
  /** The picture asked for, as a `data:` address, or that there can be none. */
  | { type: "pictured"; id: number; picture: string | null }
  /** What was asked for; null where the page has no such element. */
  | { type: "snapshot"; id: number; snapshot: Snapshot | null }
  /** The page would load again, and waits to be replaced instead. */
  | { type: "stale"; path: string; parts: number; scroll: [number, number] }
  /** The page looks as it will, for a board that shows it only then. */
  | { type: "drawn" }
  /** The page shows what was written. */
  | { type: "settled" }
  /** Scrolling the page had no use for. */
  | { type: "unused"; dx: number; dy: number }
  /** A pinch on the page, where the page has it. */
  | { type: "wheel"; x: number; y: number; dy: number; lines: boolean };

export const VERSION = 8;

/** `values` but for `names`. */
export const without = (values: Record<string, string>, names: string[]) =>
  Object.fromEntries(
    Object.entries(values).filter(([name]) => !names.includes(name)),
  );

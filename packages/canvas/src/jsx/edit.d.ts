import type { Where } from "../protocol";
import type { Piece } from "../source";

/** Replacements in the text a change was made to: from, to, with what. */
export type Edits = [number, number, string][];
export type Refused = { refused: string };
/** Classes that take the place of others: `value` for all that `owns`. */
export type Swap = { owns: (c: string) => boolean; value: string | null };

export type Change = {
  text?: string | null;
  was?: string | null;
  classes?: string | null;
  swap?: Swap[] | null;
  style?: Record<string, string | null> | null;
  /** The component there hands on the props it does not know. */
  passes?: boolean;
};

export function change(
  source: string,
  at: string,
  change: Change,
): { text: string; edits: Edits } | Refused;

export function swapped(classes: string, swaps: Swap[]): string;

export type Shape =
  | { kind: "duplicate" | "remove" | "group" }
  | {
      kind: "insert";
      where: "after" | "inside";
      piece?: Piece;
      jsx?: string;
    }
  | { kind: "move"; to: string; where: Where };

export function shape(
  source: string,
  at: string,
  op: Shape,
): { text: string; edits: Edits; at: string | null } | Refused;

/** Where a mark is once `edits` are made in the text it was of. */
export function versionOf(text: string): string;

export function inverse(source: string, edits: Edits): Edits;

export function remap(source: string, edits: Edits, at: string): string | null;

export function counterpart(
  source: string,
  at: string,
  copy: string,
  part: string,
): string;

export function copy(source: string, at: string): { text: string } | Refused;

export function change(
  source: string,
  at: string,
  change: { text?: string; was?: string; classes?: string },
): { text: string } | { refused: string };

export const PIECES: Record<"text" | "heading" | "button" | "box", string>;

export type Shape =
  | { kind: "duplicate" | "remove" | "group" }
  | {
      kind: "insert";
      where: "after" | "inside";
      piece?: keyof typeof PIECES;
      jsx?: string;
    };

export function shape(
  source: string,
  at: string,
  op: Shape,
): { text: string } | { refused: string };

export function copy(
  source: string,
  at: string,
): { text: string } | { refused: string };

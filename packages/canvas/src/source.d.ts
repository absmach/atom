export function change(
  source: string,
  at: string,
  change: { text?: string; was?: string; classes?: string },
): { text: string } | { refused: string };

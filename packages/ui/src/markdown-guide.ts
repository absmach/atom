// What a guide of our own has beyond plain Markdown: parts that open, headings
// to link to, and a word at the start of a quote that says what it is.

type Node = {
  type: string;
  value?: string;
  children?: Node[];
  data?: { hName?: string; hProperties?: Record<string, unknown> };
};

/** The id of a heading, as the documentation site makes it. */
export const anchor = (heading: string) =>
  heading
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, "")
    .replace(/\s/g, "-");

const text = (n: Node): string =>
  n.value ?? (n.children ?? []).map(text).join("");

const OPENS = /^<details>\s*<summary>([\s\S]*)<\/summary>$/;

/** `<details>`, its `<summary>` and `</details>` stand on lines of their own;
 * other HTML stays text. */
function folds(nodes: Node[]): Node[] {
  const out: Node[] = [];
  for (let i = 0; i < nodes.length; i++) {
    const n = nodes[i];
    const summary = n.type === "html" ? OPENS.exec(n.value ?? "")?.[1] : null;
    const end = summary
      ? nodes.findIndex(
          (m, j) =>
            j > i && m.type === "html" && m.value?.trim() === "</details>",
        )
      : -1;
    if (!summary || end < 0) {
      out.push(n);
      continue;
    }
    out.push({
      type: "fold",
      data: { hName: "details" },
      children: [
        {
          type: "summary",
          data: { hName: "summary" },
          children: [{ type: "text", value: summary.trim() }],
        },
        ...nodes.slice(i + 1, end),
      ],
    });
    i = end;
  }
  return out;
}

export function remarkGuide() {
  return (tree: Node) => {
    tree.children = folds(tree.children ?? []);
    const visit = (n: Node) => {
      if (n.type === "heading")
        n.data = { ...n.data, hProperties: { id: anchor(text(n)) } };
      for (const c of n.children ?? []) visit(c);
    };
    visit(tree);
  };
}

/** The headings of a page, for its contents: those of the second level. */
export function headings(body: string) {
  let code = false;
  return body.split("\n").flatMap((line) => {
    if (line.trimStart().startsWith("```")) code = !code;
    if (code || !line.startsWith("## ")) return [];
    const title = line.slice(3).replaceAll("`", "").trim();
    return [{ title, id: anchor(title) }];
  });
}

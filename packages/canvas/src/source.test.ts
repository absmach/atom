import { expect, test } from "vitest";
import type { Shape } from "./source";
import { change, copy, shape } from "./source.js";

const file = `export function A() {
  return (
    <section className="card">
      <h1>Orders</h1>
      <p className={tone}>{count} open</p>
      <Link to="/x" className='button' data-x={{ a: 1 }}>New order</Link>
      <img src="a.png" />
    </section>
  );
}
`;

test("text and classes change where the mark says", () => {
  const out = change(file, "src/a.tsx:4:6", {
    text: "Your orders",
    was: "Orders",
  });
  expect("text" in out && out.text).toContain("<h1>Your orders</h1>");
  const link = change(file, "src/a.tsx:6:6", {
    classes: "button big",
    text: "Order",
  });
  expect("text" in link && link.text).toContain(
    `<Link to="/x" className="button big" data-x={{ a: 1 }}>Order</Link>`,
  );
  const section = change(file, "src/a.tsx:3:4", { classes: "card wide" });
  expect("text" in section && section.text).toContain(
    `<section className="card wide">`,
  );
  const img = change(file, "src/a.tsx:7:6", { classes: "photo" });
  expect("text" in img && img.text).toContain(
    `<img className="photo" src="a.png" />`,
  );
});

test("null is no change", () => {
  const out = change(file, "src/a.tsx:4:6", {
    text: "Yours",
    was: "Orders",
    classes: null as unknown as undefined,
  });
  expect("text" in out && out.text).toContain("<h1>Yours</h1>");
  expect("text" in out && out.text).not.toContain("null");
});

test("what code works out is refused, with why", () => {
  const refused = (at: string, c: Parameters<typeof change>[2]) => {
    const out = change(file, at, c);
    return "refused" in out ? out.refused : "changed";
  };
  expect(refused("src/a.tsx:5:6", { text: "x" })).toMatch(/code/);
  expect(refused("src/a.tsx:5:6", { classes: "x" })).toMatch(/code/);
  expect(refused("src/a.tsx:3:4", { text: "x" })).toMatch(/other elements/);
  expect(refused("src/a.tsx:4:6", { text: "x", was: "Something" })).toMatch(
    /not what/,
  );
  expect(refused("src/a.tsx:4:7", { text: "x" })).toMatch(/changed since/);
  expect(refused("src/a.tsx:40:0", { text: "x" })).toMatch(/shorter/);
  expect(refused("src/a.tsx:4:6", { text: "a <b>" })).toMatch(/JSX/);
});

/** What `change` makes of `file` at line `line`, column `column`. */
const at = (
  file: string,
  line: number,
  column: number,
  c: Parameters<typeof change>[2],
) => {
  const out = change(file, `src/a.tsx:${line}:${column}`, c);
  return "text" in out ? out.text : `refused: ${out.refused}`;
};

test("an element inside a prop is not the element", () => {
  const src = `const a = (
  <Button icon={<i className="inside" />} className="outside">Go</Button>
);`;
  const out = at(src, 2, 2, { classes: "big", text: "Went" });
  expect(out).toContain(
    `<Button icon={<i className="inside" />} className="big">Went</Button>`,
  );
  // And the inner one is changed where it is.
  expect(at(src, 2, 16, { classes: "small" })).toContain(
    `icon={<i className="small" />} className="outside"`,
  );
});

test("classes with quotes stay JSX", () => {
  const src = `const a = <p className="a">x</p>;`;
  expect(at(src, 1, 10, { classes: `content-['"']` })).toBe(
    `const a = <p className={"content-['\\"']"}>x</p>;`,
  );
  expect(at(src, 1, 10, { classes: `content-["x"]` })).toBe(
    `const a = <p className='content-["x"]'>x</p>;`,
  );
  expect(at(src, 1, 10, { classes: "a\nb" })).toMatch(/one line/);
});

test("plain strings in braces and templates are classes too", () => {
  for (const value of [`{"a"}`, "{`a`}", `'a'`]) {
    const src = `const a = <p className=${value}>x</p>;`;
    expect(at(src, 1, 10, { classes: "b" })).toBe(
      `const a = <p className="b">x</p>;`,
    );
  }
  // biome-ignore lint/suspicious/noTemplateCurlyInString: the source tested
  const worked = "const a = <p className={`a ${b}`}>x</p>;";
  expect(at(worked, 1, 10, { classes: "b" })).toMatch(/code/);
  const twice = `const a = <p className="a" className="b">x</p>;`;
  expect(at(twice, 1, 10, { classes: "c" })).toMatch(/twice/);
});

test("what reads as a tag's end inside code is not its end", () => {
  const src = `const a = (
  <div data-x={a > b} title="1 > 0" /* > */ onClick={() => <b>no</b>}>
    It's here
  </div>
);`;
  const out = at(src, 2, 2, { classes: "box", text: "Now there" });
  expect(out).toContain(
    `<div className="box" data-x={a > b} title="1 > 0" /* > */ onClick={() => <b>no</b>}>
    Now there
  </div>`,
  );
});

test("a component with type arguments keeps them", () => {
  const src = `const a = <List<Item> items={items} />;`;
  expect(at(src, 1, 10, { classes: "list" })).toBe(
    `const a = <List<Item> className="list" items={items} />;`,
  );
});

test("text compares as the page shows it, entities and spaces read", () => {
  const src = `const a = (
  <p>
    Fish &amp;
    chips
  </p>
);`;
  const out = at(src, 2, 2, { text: "Fish & peas", was: "Fish & chips" });
  expect(out).toContain(`<p>
    Fish & peas
  </p>`);
  expect(at(src, 2, 2, { text: "x", was: "Fish &amp; chips" })).toMatch(
    /not what/,
  );
  // Typed so that it would read as an entity, it is kept as typed.
  expect(at(src, 2, 2, { text: "a &copy; b" })).toContain("a &amp;copy; b");
  expect(at(src, 2, 2, { text: "two\nlines" })).toMatch(/one line/);
});

test("an empty element takes text, a fragment child is another element", () => {
  expect(at(`const a = <p></p>;`, 1, 10, { text: "Hi", was: "" })).toBe(
    `const a = <p>Hi</p>;`,
  );
  expect(at(`const a = <p><>x</></p>;`, 1, 10, { text: "y" })).toMatch(
    /other elements/,
  );
});

test("elements in code, in a branch or a list, are found where they are", () => {
  const src = `export function A({ on }: { on: boolean }) {
  return on ? <b className="on">On</b> : items.map((i) => <li key={i}>{i}</li>);
}`;
  expect(at(src, 2, 14, { classes: "lit", text: "Lit" })).toContain(
    `<b className="lit">Lit</b>`,
  );
  expect(at(src, 2, 58, { text: "x" })).toMatch(/code/);
  expect(at(src, 2, 58, { classes: "row" })).toContain(
    `<li className="row" key={i}>`,
  );
});

test("a file that does not parse is refused, and so is a mark between elements", () => {
  expect(at(`const a = <p>x</div>;`, 1, 10, { text: "y" })).toMatch(
    /does not parse/,
  );
  expect(at(`const a = <p>x</p>;`, 1, 9, { text: "y" })).toMatch(
    /changed since/,
  );
  const spread = `const a = <p {...props} className="a">x</p>;`;
  expect(at(spread, 1, 10, { classes: "b" })).toMatch(/elsewhere/);
});

const page = `import { Card } from "./card";

export function B({ items }) {
  return (
    <main>
      <h1>Shop</h1>
      <Card title="x">
        <p>One</p>
      </Card>
      {items.map((i) => <li key={i}>{i}</li>)}
      <span>a</span> <b>b</b>
    </main>
  );
}
`;

const out = (r: { text: string } | { refused: string }) => {
  if ("refused" in r) throw new Error(r.refused);
  return r.text;
};

test("a copy goes right after the element, indented as it is", () => {
  expect(out(shape(page, "a.tsx:7:6", { kind: "duplicate" }))).toContain(
    `      <Card title="x">
        <p>One</p>
      </Card>
      <Card title="x">
        <p>One</p>
      </Card>
`,
  );
  // One that shares its line gets its copy on the same line.
  expect(out(shape(page, "a.tsx:11:21", { kind: "duplicate" }))).toContain(
    "<span>a</span> <b>b</b> <b>b</b>",
  );
});

test("removing takes the element's lines, or only it where it shares one", () => {
  const gone = out(shape(page, "a.tsx:7:6", { kind: "remove" }));
  expect(gone).not.toContain("Card title");
  expect(gone).toContain("      <h1>Shop</h1>\n      {items.map");
  expect(out(shape(page, "a.tsx:11:6", { kind: "remove" }))).toContain(
    "      <b>b</b>",
  );
});

test("grouping puts it in a box of its own, one level in", () => {
  expect(out(shape(page, "a.tsx:7:6", { kind: "group" }))).toContain(
    `      <div>
        <Card title="x">
          <p>One</p>
        </Card>
      </div>
`,
  );
  // What code returns can be grouped too: it stays one element.
  expect(out(shape(page, "a.tsx:5:4", { kind: "group" }))).toContain(
    "    <div>\n      <main>",
  );
  expect(out(shape(page, "a.tsx:11:21", { kind: "group" }))).toContain(
    "<div><b>b</b></div>",
  );
});

test("a new piece goes after the element or inside it, last", () => {
  expect(
    out(
      shape(page, "a.tsx:6:6", {
        kind: "insert",
        where: "after",
        piece: "button",
      }),
    ),
  ).toContain(`      <h1>Shop</h1>\n      <button type="button"`);
  expect(
    out(
      shape(page, "a.tsx:7:6", {
        kind: "insert",
        where: "inside",
        piece: "text",
      }),
    ),
  ).toContain(
    `        <p>One</p>
        <p>New text</p>
      </Card>`,
  );
  expect(
    out(
      shape(page, "a.tsx:8:8", {
        kind: "insert",
        where: "inside",
        piece: "text",
      }),
    ),
  ).toContain("<p>One<p>New text</p></p>");
});

test("what would break the code is refused, and says why", () => {
  const refused = (at: string, op: Shape) => {
    const r = shape(page, at, op);
    return "refused" in r ? r.refused : null;
  };
  // The root and an element made in a callback are code's values.
  expect(refused("a.tsx:5:4", { kind: "duplicate" })).toMatch(/value of/);
  expect(refused("a.tsx:5:4", { kind: "remove" })).toMatch(/value of/);
  expect(refused("a.tsx:10:24", { kind: "remove" })).toMatch(/value of/);
  expect(
    refused("a.tsx:6:6", {
      kind: "insert",
      where: "inside",
      piece: "nope" as "text",
    }),
  ).toMatch(/no piece/);
  expect(
    refused("a.tsx:10:24", { kind: "insert", where: "after", piece: "text" }),
  ).toMatch(/value of/);
  expect(refused("a.tsx:3:0", { kind: "group" })).toMatch(/changed since/);
});

test("a copied element is pasted only where its parts are", () => {
  const card = out(copy(page, "a.tsx:7:6"));
  expect(card).toBe(`<Card title="x">\n  <p>One</p>\n</Card>`);
  // Here, where Card is imported, indented to its place.
  expect(
    out(
      shape(page, "a.tsx:6:6", { kind: "insert", where: "after", jsx: card }),
    ),
  ).toContain(
    `      <h1>Shop</h1>
      <Card title="x">
        <p>One</p>
      </Card>`,
  );
  const other = `export const C = () => (\n  <div>\n    <p>x</p>\n  </div>\n);\n`;
  const paste = (jsx: string) => {
    const r = shape(other, "c.tsx:3:4", {
      kind: "insert",
      where: "after",
      jsx,
    });
    return "refused" in r ? r.refused : r.text;
  };
  expect(paste(card)).toMatch(/uses Card, which this file does not have/);
  expect(paste(out(copy(page, "a.tsx:10:24")))).toMatch(/reads values/);
  expect(paste("<p>a</p><p>b</p>")).toMatch(/not one element/);
  expect(paste(`<p className={"x"}>Plain</p>`)).toContain(
    `    <p>x</p>\n    <p className={"x"}>Plain</p>`,
  );
});

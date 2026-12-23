import { expect, test } from "vitest";
import type { Where } from "../protocol";
import type { Shape } from "./edit";
import {
  change,
  copy,
  counterpart,
  inverse,
  remap,
  shape,
  versionOf,
} from "./edit.js";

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

test("a component gets a class or a style only where it takes one already", () => {
  const src = `const a = <List<Item> items={items} />;`;
  expect(at(src, 1, 10, { classes: "list" })).toMatch(/List is a component/);
  expect(at(src, 1, 10, { style: { width: "9px" } })).toMatch(/no style/);
  const has = `const a = <Ui.List<Item> className="list" />;`;
  expect(at(has, 1, 10, { classes: "row" })).toBe(
    `const a = <Ui.List<Item> className="row" />;`,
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
  const spread = `const a = <p className="a" {...props}>x</p>;`;
  expect(at(spread, 1, 10, { classes: "b" })).toMatch(/elsewhere/);
  // What is said after them wins.
  const after = `const a = <p {...props} className="a">x</p>;`;
  expect(at(after, 1, 10, { classes: "b" })).toContain(`className="b"`);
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
  expect(refused("a.tsx:10:24", { kind: "remove" })).toMatch(/row of a list/);
  expect(
    refused("a.tsx:6:6", {
      kind: "insert",
      where: "inside",
      piece: "nope" as "text",
    }),
  ).toMatch(/no piece/);
  expect(
    refused("a.tsx:10:24", { kind: "insert", where: "after", piece: "text" }),
  ).toMatch(/row of a list/);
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

// ---- As the UIs that agents make are written ----

const kit = `export function Favorites({ rows, error, mark }) {
  return (
    <Screen id="favorites" title="My favorites">
      <Head title="Favorites" hint="Starred"><Link className="btn" to="/new"><Icon name="plus" />Add one</Link></Head>
      {error && <p className="error">{error}</p>}
      <span className={cn("row p-2", mark && "p-4")}>Tags</span>
      <ul className="items">
        {rows.map((d) => (
          <li key={d.id}>
            <b>Name</b>
            <i style={{ width: 10, color: "red" }}>x</i>
          </li>
        ))}
      </ul>
      {mark ? <em>On</em> : <em>Off</em>}
    </Screen>
  );
}
`;
/** The mark of what begins with `text` in `kit`. */
const mark = (text: string, source = kit) => {
  const before = source.slice(0, source.indexOf(text)).split("\n");
  return `src/kit.tsx:${before.length}:${before.at(-1)?.length}`;
};
const made = (out: ReturnType<typeof shape> | ReturnType<typeof change>) =>
  "refused" in out ? `refused: ${out.refused}` : out.text;

test("words a component is given as a prop are changed there", () => {
  const head = (text: string, was: string) =>
    made(change(kit, mark("<Head"), { text, was }));
  expect(head("Starred things", "Favorites")).toBe(
    kit.replace(`title="Favorites"`, `title="Starred things"`),
  );
  expect(head('The "best"', "Starred")).toContain(`hint='The "best"'`);
  expect(head("x", "Elsewhere")).toMatch(/^refused: /);
});

test("words beside other elements are changed alone", () => {
  expect(
    made(change(kit, mark("<Link"), { text: "New {one}", was: "Add one" })),
  ).toBe(kit.replace("/>Add one", `/>{"New {one}"}`));
});

test("a style is added, changed and taken away, and only that", () => {
  const style = (at: string, style: Record<string, string | null>) =>
    made(change(kit, mark(at), { style }));
  expect(style("<ul", { padding: "12px", color: "var(--text)" })).toBe(
    kit.replace("<ul ", `<ul style={{ padding: 12, color: "var(--text)" }} `),
  );
  const own = '{{ width: 10, color: "red" }}';
  const to = (s: string) => kit.replace(own, s);
  expect(style("<i ", { width: "20.5px" })).toBe(
    to(`{{ width: 20.5, color: "red" }}`),
  );
  expect(style("<i ", { width: null })).toBe(to(`{{ color: "red" }}`));
  expect(style("<i ", { color: null })).toBe(to(`{{ width: 10 }}`));
  expect(style("<i ", { color: null, gap: "4px" })).toBe(
    to(`{{ width: 10, gap: 4 }}`),
  );
  expect(style("<i ", { color: null, width: null })).toBe(
    kit.replace(` style=${own}`, ""),
  );
  expect(
    at(`const a = <p style={s}>x</p>;`, 1, 10, { style: { gap: "1px" } }),
  ).toMatch(/worked out by code/);
  expect(
    at(`const a = <p style={{ ...s }}>x</p>;`, 1, 10, {
      style: { gap: "1px" },
    }),
  ).toBe(`const a = <p style={{ ...s, gap: 1 }}>x</p>;`);
});

test("a class takes the place of its kind, in cn() too", () => {
  const swap = [{ owns: (c: string) => /^p-/.test(c), value: "p-6" }];
  expect(at(`const a = <p className="p-2 md:p-3 b" />;`, 1, 10, { swap })).toBe(
    `const a = <p className="p-6 md:p-3 b" />;`,
  );
  expect(made(change(kit, mark("<span"), { swap }))).toContain(
    `cn("row", mark && "p-4", "p-6")`,
  );
  expect(at(`const a = <p className={x} />;`, 1, 10, { swap })).toMatch(
    /worked out by code/,
  );
});

test("an element is moved with its lines, and stays picked", () => {
  const move = (from: string, to: string, where: Where) =>
    shape(kit, mark(from), { kind: "move", to: mark(to), where });
  const lines = kit.split("\n");
  const error = lines.findIndex((l) => l.includes("{error &&"));
  const span = lines.findIndex((l) => l.includes("<span"));
  const swappedLines = [...lines];
  [swappedLines[error], swappedLines[span]] = [lines[span], lines[error]];
  // What shows it at times goes with it.
  for (const out of [
    move("<p className", "<span", "after"),
    move("<span", "<p className", "before"),
  ])
    expect(made(out)).toBe(swappedLines.join("\n"));
  const out = move("<p className", "<span", "after");
  expect("at" in out && out.at).toBe(
    mark("<p className", swappedLines.join("\n")),
  );
  // Into another, with its lines' indent.
  const list = move("<ul", "<Head", "before");
  expect(made(list)).toContain(`      <ul className="items">
        {rows.map((d) => (
          <li key={d.id}>`);
  expect("at" in list && list.at).toBe(mark("<ul", made(list)));
  const b = move("<b>", "<i ", "after");
  expect(made(b)).toContain(`x</i>\n            <b>Name</b>\n`);
});

test("a move that would break the code, or the data's order, is refused", () => {
  const move = (from: string, to: string, where: Where = "after") =>
    made(shape(kit, mark(from), { kind: "move", to: mark(to), where }));
  expect(move("<li", "<span")).toMatch(/row of a list/);
  expect(move("<b>", "<span")).toMatch(/leave the code/);
  expect(move("<span", "<b>")).toMatch(/leave the code/);
  expect(move("<em>On", "<span")).toMatch(/another in its place/);
  expect(move("<ul", "<ul", "inside")).toMatch(/itself/);
  expect(move("<Screen", "<ul")).toMatch(/^refused/);
});

test("what is made is picked next, and marks follow a change", () => {
  const twice = shape(kit, mark("<span"), { kind: "duplicate" });
  if ("refused" in twice) throw new Error(twice.refused);
  const line = Number(mark("<span").split(":")[1]);
  expect(twice.at).toBe(`src/kit.tsx:${line + 1}:6`);
  expect(remap(kit, twice.edits, mark("<ul"))).toBe(mark("<ul", twice.text));
  expect(remap(kit, twice.edits, mark("<Head"))).toBe(mark("<Head"));
  const gone = shape(kit, mark("<ul"), { kind: "remove" });
  if ("refused" in gone) throw new Error(gone.refused);
  expect([gone.at, remap(kit, gone.edits, mark("<b>"))]).toEqual([null, null]);
});

test("marks follow into what is moved, or put in a box", () => {
  const all = ["<ul", "<li", "<b>", "<span", "<Head"];
  const follow = (op: Parameters<typeof shape>[2]) => {
    const out = shape(kit, mark("<ul"), op);
    if ("refused" in out) throw new Error(out.refused);
    for (const e of all)
      expect(remap(kit, out.edits, mark(e))).toBe(mark(e, out.text));
    expect(out.at).toBe(
      mark(op.kind === "group" ? "<div>\n" : "<ul", out.text),
    );
  };
  follow({ kind: "group" });
  follow({ kind: "move", to: mark("<span"), where: "before" });
  follow({ kind: "move", to: mark("<span"), where: "after" });
});

test("any of its styles are taken away together, with what else is asked", () => {
  const all = { color: '"red"', height: "1", width: "2", gap: "3" };
  const keys = Object.keys(all) as (keyof typeof all)[];
  const p = (props: string[]) =>
    `const a = <p${props.length ? ` style={{ ${props.join(", ")} }}` : ""}>x</p>;`;
  const said = (k: keyof typeof all) => `${k}: ${all[k]}`;
  for (let some = 1; some < 16; some++) {
    const gone = keys.filter((_, i) => some & (1 << i));
    const stay = keys.filter((k) => !gone.includes(k)).map(said);
    const none = Object.fromEntries(gone.map((k) => [k, null]));
    const style = (style: Record<string, string | null>) =>
      made(change(p(keys.map(said)), "a.tsx:1:10", { style }));
    expect(style(none)).toBe(p(stay));
    expect(style({ ...none, top: "5px" })).toBe(p([...stay, "top: 5"]));
  }
});

test("what takes its props from code is not pasted where they are not", () => {
  const page = "function A() {\n  return <main><p>x</p></main>;\n}\n";
  for (const jsx of [
    "<button {...props}>Pay</button>",
    "<div><a {...rest} /></div>",
    "<div>{...rows}</div>",
  ])
    expect(
      shape(page, "a.tsx:2:15", { kind: "insert", where: "after", jsx }),
    ).toEqual({
      refused: expect.stringMatching(/reads values of its component's code/),
    });
});

// As the gateway's `version` in Proton's `run/gateway.rs`, in the same words.
test("a text has a version of its own", () => {
  expect(versionOf("café\n")).toBe("6-ff2f5979");
  expect(versionOf("")).toBe("0-811c9dc5");
});

test("edits are taken back by their inverse, and places with them", () => {
  const file = "const a = <p style={{ color: 1, gap: 2 }}>One</p>;";
  const out = change(file, "a.tsx:1:10", {
    text: "Three",
    style: { color: null, top: "5px" },
  });
  if ("refused" in out) throw new Error(out.refused);
  const back = inverse(file, out.edits);
  let text = out.text;
  for (const [start, end, put] of [...back].sort((a, b) => b[0] - a[0]))
    text = text.slice(0, start) + put + text.slice(end);
  expect(text).toBe(file);
  expect(remap(out.text, back, "a.tsx:1:10")).toBe("a.tsx:1:10");
});

test("finds a part of a copy by the one it was copied from", () => {
  const text = `const A = () => (
  <ul>
    <li>
      <b>One</b> <i>row</i>
    </li>
  </ul>
);`;
  const out = shape(text, "a.tsx:3:4", { kind: "duplicate" });
  if ("refused" in out) throw new Error(out.refused);
  const part = counterpart(
    out.text,
    "a.tsx:3:4",
    out.at as string,
    "a.tsx:4:17",
  );
  const then = change(out.text, part, { text: "copy" });
  if ("refused" in then) throw new Error(then.refused);
  expect(then.text.match(/<i>.*<.i>/g)).toEqual(["<i>row</i>", "<i>copy</i>"]);
});

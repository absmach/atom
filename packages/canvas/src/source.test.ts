import { expect, test } from "vitest";
import { change } from "./source.js";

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

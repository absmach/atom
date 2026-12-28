import { describe, expect, it } from "vitest";
import { place, quoted } from "./cedar";
import {
  type Field,
  type FieldType,
  found,
  links,
  type Model,
  type Node,
} from "./model";
import { fit, nameSize, WIDTH, zoomAt } from "./view";

const field = (name: string, ty: FieldType, more = {}): Field => ({
  name,
  ty,
  optional: false,
  unique: false,
  implicit: false,
  ...more,
});
const text = { kind: "scalar", scalar: "text" } as const;
const model = (name: string, fields: Field[]): Model => ({
  name,
  table: name.toLowerCase(),
  scope: { kind: "global" },
  fields: Object.fromEntries(fields.map((f) => [f.name, f])),
  indexes: [],
  access: { actions: {}, fields: {}, custom: {} },
  skip: {},
});
const models = {
  Tag: model("Tag", [field("note", { kind: "ref", target: "Note" })]),
  Notebook: model("Notebook", [field("name", text)]),
  Note: model("Note", [
    field("title", text),
    field("tags", { kind: "many", target: "Tag", through: "NoteTag" }),
  ]),
};

describe("the model graph", () => {
  it("finds a model by its name, then by a field's", () => {
    expect(found(models, " note")).toEqual(["Note", "Notebook", "Tag"]);
    expect(found(models, "TITLE")).toEqual(["Note"]);
    expect(found(models, " ")).toEqual([]);
  });

  it("lists links both ways", () => {
    const { out, into } = links(models, models.Note);
    expect(out).toEqual([{ label: "tags → Tag[] via NoteTag", to: "Tag" }]);
    expect(into).toEqual([{ label: "Tag.note", to: "Tag" }]);
  });

  it("fits every box, and zooms around the pointer", () => {
    const nodes = [
      { x: 0, y: 0, h: 100 },
      { x: 3000, y: 900, h: 100 },
    ] as Node[];
    const size = { w: 1000, h: 600 };
    const v = fit(nodes, size);
    expect(v.x).toBeGreaterThanOrEqual(0);
    expect(v.x + (3000 + WIDTH) * v.zoom).toBeLessThanOrEqual(size.w);
    const near = zoomAt(v, 2, 100, 50);
    expect((100 - near.x) / near.zoom).toBeCloseTo((100 - v.x) / v.zoom);
    // A name reads as well from afar, as long as it fits its box.
    expect(nameSize(5, 0.5) * 0.5).toBe(14);
    expect(nameSize(30, 0.2) * 30 * 0.62).toBeLessThan(WIDTH);
  });
});

describe("a problem's place", () => {
  const at = (text: string, path: string) => {
    const r = place(text, path);
    return r && text.slice(r.from, r.to);
  };
  const schema = `// entity Order is below
@tenant
entity Shop { total: Long };
entity Order, Refund in [Shop] {
  @default("total: 1") note?: String,
  total: Long,
};`;

  it("is a model or its field, not a word in a comment", () => {
    expect(place(schema, "Order")?.from).toBe(schema.indexOf("Order, Refund"));
    expect(at(schema, "Refund.note")).toBe("note");
    expect(place(schema, "model.Order.fields.total")?.from).toBe(
      schema.lastIndexOf("total"),
    );
    expect(at(schema, "Order.missing")).toBe("Order");
    expect(at(schema, "Nothing")).toBeNull();
  });

  it("is a policy or a line", () => {
    const rules = `// permit (
permit (a);
forbid (b)
when { c };`;
    expect(at(rules, "policy 2")).toBe("forbid (b)\nwhen { c };");
    expect(at(rules, "line 2")).toBe("permit (a);");
    expect(at(rules, "policy 9")).toBeNull();
  });

  it("knows a comment or a string, where nothing is completed", () => {
    expect(quoted('x == "a\\" b')).toBe(true);
    expect(quoted("a // b")).toBe(true);
    expect(quoted('x == "a // b" && ')).toBe(false);
  });
});

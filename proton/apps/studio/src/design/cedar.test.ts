import { CompletionContext } from "@codemirror/autocomplete";
import { EditorState } from "@uiw/react-codemirror";
import { expect, test } from "vitest";
import { calls, place } from "./cedar";

test("a problem's place is found in code and in proton.toml", () => {
  const at = (text: string, path: string) => {
    const r = place(text, path);
    return r && text.slice(r.from, r.to);
  };
  const code = "// export reserve\nexport const reserve = item.prise * 2\n";
  expect(at(code, "line 2, column 29")).toBe("prise");
  expect(at(code, "export reserve")).toBe("reserve");
  const toml =
    '# "Item.reserve"\n[operations."Item.reserve"]\n[settings]\nAPP_MOST = 1\n';
  expect(place(toml, 'operations."Item.reserve"')?.from).toBe(30);
  expect(at(toml, "settings.APP_MOST")).toBe("APP_MOST");
  expect(at(toml, "settings")).toBe(null);
});

test("the code completes its models, then their calls", () => {
  const labels = (doc: string) => {
    const state = EditorState.create({ doc });
    const found = calls(["Item", "Order"])(
      new CompletionContext(state, doc.length, false),
    );
    return found?.options.map((o) => o.label);
  };
  expect(labels("await db.")).toEqual(["Item", "Order"]);
  expect(labels("await db.Item.")).toContain("hold");
  expect(labels("await ")).toBeUndefined();
});

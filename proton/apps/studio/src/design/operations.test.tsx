import { NavigationProvider } from "@atom/ui/navigation";
import { CompletionContext } from "@codemirror/autocomplete";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { EditorState } from "@uiw/react-codemirror";
import { expect, test, vi } from "vitest";
import { calls, place } from "./cedar";
import { type Operation, Operations } from "./operations";
import { script } from "./source";

const reserve: Operation = {
  name: "Item.reserve",
  model: "Item",
  input: {
    quantity: { type: "Long" },
    note: { type: "String", optional: true },
  },
  result: "Reservation",
  handler: { script: { file: "operations/reserve.ts", export: "reserve" } },
  who: [["Everyone", null]],
  opens: [
    ["Reservation", "create"],
    ["Item", "update .stock"],
  ],
};

const server = vi.hoisted(() => ({ ask: vi.fn() }));
vi.mock("../server", () => server);

test("an operation says what it does and opens its code", async () => {
  const answers: Record<string, unknown> = {
    "/operations": { operations: [reserve], settings: [] },
  };
  server.ask.mockImplementation(async (path: string) => answers[path]);
  const open = vi.fn();
  render(
    <QueryClientProvider client={new QueryClient()}>
      <NavigationProvider
        value={{
          Link: ({ scroll: _, replace: __, ...link }) => <a {...link} />,
          pathname: "/",
          search: new URLSearchParams(),
          navigate: vi.fn(),
        }}
      >
        <Operations onOpen={open} />
      </NavigationProvider>
    </QueryClientProvider>,
  );
  await screen.findByText("create Reservation, update stock of Item");
  await userEvent.click(screen.getByText("operations/reserve.ts"));
  expect(open).toHaveBeenCalledWith({
    file: "operations/reserve.ts",
    path: "export reserve",
  });
});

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

test("a file is started with what it has to export", () => {
  expect(script("operations/reserve.ts", [reserve])).toBe(
    'import type { Operation } from "./atom"\n\n' +
      'export const reserve: Operation<"Item.reserve"> = async ({ fail }) => {\n' +
      '  return fail("not written yet")\n}\n',
  );
  expect(script("operations/a/b.ts", [])).toContain('"../atom"');
});

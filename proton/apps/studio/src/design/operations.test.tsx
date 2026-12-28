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
import { named } from "./try-operation";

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
  table: "reservation",
  opens: [
    {
      model: "Item",
      target: "update",
      roles: ["buyer"],
      when: null,
      except: ["price"],
    },
  ],
};

// What a select asks of a browser, and jsdom does not have.
Element.prototype.hasPointerCapture = () => false;
Element.prototype.scrollIntoView = () => {};
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

const server = vi.hoisted(() => ({ ask: vi.fn() }));
vi.mock("../server", () => server);

test("a call is tried as one of the app's people", async () => {
  const people = [
    {
      identifier: "ben",
      name: "Ben",
      tenants: [{ id: "t1", name: "North", roles: ["buyer"] }],
    },
  ];
  const answers: Record<string, unknown> = {
    "/operations": { operations: [reserve], settings: [] },
    "/run": { up: true, heard: { people } },
    "/operations/records": { items: [{ id: "item-1234", title: "Lamp" }] },
    "/operations/call": { id: "made" },
  };
  let fails = false;
  server.ask.mockImplementation(async (path: string) => {
    if (fails && path === "/operations/call") throw new Error("no answer");
    return answers[path];
  });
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
  await screen.findByText("update Item, but not its price");
  await userEvent.click(screen.getByText("operations/reserve.ts"));
  expect(open).toHaveBeenCalledWith({
    file: "operations/reserve.ts",
    path: "export reserve",
  });
  await userEvent.click(screen.getByText("Try it"));
  await userEvent.click(await screen.findByRole("combobox", { name: "Item" }));
  await userEvent.click(
    await screen.findByRole("option", { name: "Lamp · 1234" }),
  );
  // One more than a page can count to.
  await userEvent.type(screen.getByLabelText("quantity"), "9007199254740993");
  const call = () => userEvent.click(screen.getByText("Call Item.reserve"));
  const bodies = () =>
    server.ask.mock.calls
      .filter(([path]) => path === "/operations/call")
      .map(([, { body }]) => body);
  fails = true;
  await call();
  await screen.findByText("no answer");
  fails = false;
  await call();
  expect((await screen.findByText("made")).closest("a")?.href).toContain(
    "table=reservation&column=id&value=made",
  );
  await call();
  await vi.waitFor(() => expect(bodies()).toHaveLength(3));
  const [first, again, another] = bodies();
  expect(first).toEqual({
    who: "ben",
    tenant: "t1",
    operation: "Item.reserve",
    id: "item-1234",
    typed: { quantity: "9007199254740993" },
    retry_key: expect.any(String),
  });
  // Once, however often it is asked until it answers; then it is a new call.
  expect(again).toEqual(first);
  expect(another.retry_key).not.toBe(first.retry_key);
});

test("a record is named by its first text", () => {
  expect(named({ id: "a-1234", shop_id: "x", title: "Lamp" })).toBe(
    "Lamp · 1234",
  );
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

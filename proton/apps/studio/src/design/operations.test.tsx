import { NavigationProvider } from "@atom/ui/navigation";
import { CompletionContext } from "@codemirror/autocomplete";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { EditorState } from "@uiw/react-codemirror";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Project } from "../project";
import { ServerError } from "../server";
import { forgetCalls, type Made, placeOf } from "./calls";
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
  result: {
    type: "Fields",
    fields: {
      reservation: { type: "Record", model: "Reservation" },
      remaining: { type: "Long" },
    },
  },
  handler: { script: { file: "operations/reserve.ts", export: "reserve" } },
  who: [["Everyone", null]],
  tables: { Reservation: "reservation" },
  opens: [
    {
      model: "Item",
      target: "update",
      roles: ["buyer"],
      when: null,
      except: ["price"],
    },
  ],
  jobs: [
    {
      name: "close_shop",
      on: "Shop",
      role: "jobs",
      when: "every 1d at 02:00 UTC",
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
vi.mock("../server", async (actual) => ({
  ...(await actual<typeof import("../server")>()),
  ...server,
}));

const pay: Operation = {
  ...reserve,
  name: "Item.pay",
  handler: { script: { file: "operations/pay.ts", export: "pay" } },
  outside: { hosts: ["api.pay.example"], secrets: ["APP_PAY_KEY"] },
  opens: [],
  jobs: [],
};
const heard = {
  name: "payment",
  role: "payments",
  handler: { script: { file: "operations/pay.ts", export: "heard" } },
  hosts: [],
  secrets: ["APP_PAY_SIGNS"],
};

const project = { database: "sqlite", dir: "/shop" } as Project;
beforeEach(() => forgetCalls(placeOf(project)));
afterEach(cleanup);

/** The page with "Try it" open, and what Atom does with a call. */
async function trying(called: () => Promise<Made>) {
  const people = [
    {
      identifier: "ben",
      name: "Ben",
      tenants: [
        { id: "t1", name: "North", roles: ["buyer"] },
        { id: "t2", name: "South", roles: ["buyer"] },
      ],
    },
  ];
  const answers: Record<string, unknown> = {
    "/operations": {
      operations: [reserve],
      hooks: [],
      settings: [],
      jobs: [
        {
          name: "render",
          on: "Item",
          role: "printers",
          when: "right after Item.create",
        },
      ],
    },
    "/run": { up: true, heard: { people } },
    "/operations/records": { items: [{ id: "item-1234", title: "Lamp" }] },
    "/project": project,
  };
  server.ask.mockReset();
  server.ask.mockImplementation(async (path: string) =>
    path === "/operations/call" ? called() : answers[path],
  );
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
  expect(screen.getByText(/as jobs, job close_shop/)).toBeTruthy();
  const mine = screen.getByRole("region", { name: "Jobs for your server" });
  expect(mine.textContent).toContain("render on Item, right after Item.create");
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
  const call = screen.getByRole("button", { name: "Call Item.reserve" });
  return {
    call: () => userEvent.click(call),
    bodies: () =>
      server.ask.mock.calls
        .filter(([path]) => path === "/operations/call")
        .map(([, { body }]) => body),
  };
}

const lost = () => new ServerError("no answer, so it may have been done", 504);

test("a call is tried as one of the app's people, once until it answers", async () => {
  let answer = async (): Promise<Made> => {
    throw lost();
  };
  const { call, bodies } = await trying(() => answer());
  // One more than a page can count to.
  await userEvent.type(screen.getByLabelText("quantity"), "9007199254740993");
  await call();
  await screen.findByText(/may have been done/);
  answer = async () => ({ result: { reservation: "made", remaining: 3 } });
  await call();
  expect((await screen.findByText("made")).closest("a")?.href).toContain(
    "table=reservation&column=id&value=made",
  );
  expect(screen.getByRole("status").textContent).toContain("remaining: 3");
  expect(screen.queryByText(/may have been done/)).toBeNull();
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
  expect(again).toEqual(first);
  expect(another.retry_key).not.toBe(first.retry_key);
});

test("a call without an answer is there after the page was left", async () => {
  const none = await trying(() => Promise.reject(lost()));
  await userEvent.type(screen.getByLabelText("quantity"), "2");
  await none.call();
  await screen.findByText(/may have been done/);
  const [first] = none.bodies();
  cleanup();

  // It is refused for now, which says nothing of the first time.
  let answer = async (): Promise<Made> => {
    throw new ServerError("the app does not run", 400);
  };
  const { bodies } = await trying(() => answer());
  const again = () => userEvent.click(screen.getByText("Call it again"));
  screen.getByText("Ben in North, Lamp · 1234, quantity 2");
  await again();
  await screen.findByText("the app does not run");
  answer = async () => ({ result: { reservation: "made" } });
  await again();
  await screen.findByText("made");
  expect(bodies()).toEqual([first, first]);
  expect(screen.queryByText("Call it again")).toBeNull();
});

test("the same call is one in whatever order it is typed", async () => {
  const page = () => trying(() => Promise.reject(lost()));
  const type = (field: string, text: string) =>
    userEvent.type(screen.getByLabelText(field), text);
  const first = await page();
  await type("quantity", "2");
  await type("note", "soon");
  await first.call();
  await screen.findByText(/may have been done/);
  const [asked] = first.bodies();
  cleanup();

  const second = await page();
  await type("note", "soon");
  await type("quantity", "2");
  await second.call();
  await vi.waitFor(() => expect(second.bodies()).toEqual([asked]));
  // Another note is another call; one that was emptied is none.
  await userEvent.clear(screen.getByLabelText("note"));
  await second.call();
  await vi.waitFor(() => expect(second.bodies()).toHaveLength(2));
  const emptied = second.bodies()[1];
  expect(emptied.retry_key).not.toBe(asked.retry_key);
  cleanup();

  const third = await page();
  await type("quantity", "2");
  await third.call();
  await vi.waitFor(() => expect(third.bodies()).toHaveLength(1));
  expect(third.bodies()[0].retry_key).toBe(emptied.retry_key);
});

test("a refused call is a new one the next time", async () => {
  const { call, bodies } = await trying(() =>
    Promise.reject(new ServerError("422: not enough", 400)),
  );
  await userEvent.type(screen.getByLabelText("quantity"), "50");
  await call();
  await screen.findByText("422: not enough");
  expect(screen.queryByText("Call it again")).toBeNull();
  await call();
  await vi.waitFor(() => expect(bodies()).toHaveLength(2));
  const [first, second] = bodies();
  expect(second.retry_key).not.toBe(first.retry_key);
});

test("what came of a call is not said of another", async () => {
  const waits: ((made: Made) => void)[] = [];
  const { call } = await trying(() => new Promise((done) => waits.push(done)));
  const quantity = screen.getByLabelText("quantity");
  await userEvent.type(quantity, "2");
  await call();
  waits[0]({ result: { reservation: "first" } });
  await screen.findByText("first");
  await userEvent.type(quantity, "0");
  expect(screen.queryByText("first")).toBeNull();

  // Nor when the answer comes after the change.
  await call();
  await userEvent.click(screen.getByRole("combobox", { name: "As" }));
  await userEvent.click(screen.getByRole("option", { name: /South/ }));
  screen.getByText("Waiting for the answer…");
  waits[1]({ result: { reservation: "late" } });
  await vi.waitFor(() =>
    expect(screen.queryByText("Waiting for the answer…")).toBeNull(),
  );
  expect(screen.queryByText("late")).toBeNull();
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
  const code = { operations: [reserve, pay], hooks: [heard] };
  expect(script("operations/reserve.ts", code)).toBe(
    'import type { Operation } from "./atom"\n\n' +
      'export const reserve: Operation<"Item.reserve"> = async ({ fail }) => {\n' +
      '  return fail("not written yet")\n}\n',
  );
  const both = script("operations/pay.ts", code);
  expect(both).toContain('import type { AppFunction, Hook } from "./atom"');
  expect(both).toContain('export const pay: AppFunction<"Item.pay">');
  expect(both).toContain('export const heard: Hook<"payment">');
  const deep = { script: { file: "operations/a/b.ts", export: "b" } };
  const below = { operations: [{ ...reserve, handler: deep }], hooks: [] };
  expect(script("operations/a/b.ts", below)).toContain('"../atom"');
});

test("a function and a hook say what they reach", async () => {
  server.ask.mockImplementation(async (path: string) =>
    path === "/operations"
      ? { operations: [pay], hooks: [heard], settings: [], jobs: [] }
      : project,
  );
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Operations onOpen={vi.fn()} />
    </QueryClientProvider>,
  );
  const of = (name: string) => screen.findByRole("region", { name });
  const text = (await of("Item.pay")).textContent;
  expect(text).toContain("Sends toapi.pay.example");
  expect(text).toContain("APP_PAY_KEY");
  const hook = (await of("Hook payment")).textContent;
  expect(hook).toContain("POST /app/hooks/payment");
  expect(hook).toContain("Runs aspayments");
  expect(hook).toContain("no other service");
});

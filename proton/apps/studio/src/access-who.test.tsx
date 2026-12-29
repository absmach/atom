import { NavigationProvider } from "@atom/ui/navigation";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import { columns, found as find, Who } from "./access-who";

const found = vi.hoisted(() => ({
  status: [] as string[],
  said: [] as unknown[],
}));
vi.mock("./server", () => ({
  ask: async (path: string) =>
    ({
      "/matrix": { roles: [], cells: [], said: found.said },
      "/checks": { findings: found.status.map((status) => ({ status })) },
      "/tests": { ok: [true] },
    })[path],
}));

afterEach(cleanup);

const show = () =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <NavigationProvider
        value={{
          Link: ({ scroll: _, replace: __, ...link }) => <a {...link} />,
          pathname: "/access",
          search: new URLSearchParams(),
          navigate: vi.fn(),
        }}
      >
        <Who />
      </NavigationProvider>
    </QueryClientProvider>,
  );

test.each([
  [
    "what was skipped is no failure",
    ["proved", "skipped"],
    "1 check holds, 1 skipped",
    "emerald",
  ],
  [
    "what is not known is no failure",
    ["proved", "unknown"],
    "1 of 2 checks hold",
    "amber",
  ],
  [
    "a broken rule is one",
    ["proved", "unknown", "refuted"],
    "1 of 3 checks hold",
    "destructive",
  ],
])("%s", async (_, status, says, color) => {
  found.status = status;
  show();
  const link = await screen.findByRole("link", { name: /checks? hold/ });
  expect(link.textContent).toBe(says);
  expect(link.querySelector("svg")?.getAttribute("class")).toContain(color);
});
test("a short model leaves no gap beside a long one", () => {
  const model = (model: string, rules: number, when: string | null = null) => ({
    model,
    who: [
      ["member", Array(rules).fill({ when, actions: ["read"], except: [] })],
    ] as Parameters<typeof columns>[0][number]["who"],
  });
  const names = (...all: Parameters<typeof columns>[0]) =>
    columns(all).map((c) => c.map(({ at, of }) => `${at} ${of.model}`));
  expect(
    names(model("A", 8), model("B", 3), model("C", 3), model("D", 9)),
  ).toEqual([
    ["0 A", "3 D"],
    ["1 B", "2 C"],
  ]);
  // A condition that is shown takes a second line, a longer one is folded.
  const short = "x".repeat(70);
  const long = "x".repeat(700);
  expect(
    names(model("A", 4, short), model("B", 4, long), model("C", 1)),
  ).toEqual([["0 A"], ["1 B", "2 C"]]);
  expect(names()).toEqual([[], []]);
});

const may = (...actions: string[]) => ({ when: null, actions, except: [] });
const SAID: Parameters<typeof find>[0] = [
  {
    model: "Page",
    who: [
      ["admin", [may("read"), may("update", "delete")]],
      ["guest", [{ ...may("read"), when: "team is the caller's" }]],
    ],
  },
  { model: "Team", who: [["admin", [may("read", "delete")]]] },
  { model: "Draft", who: [] },
];

test("a model is found by its name, a rule by its role or action", () => {
  const names = (sought: string) =>
    find(SAID, sought, ["admin", "guest"]).map(({ model, who }) => [
      model,
      ...who.map(([role, may]) => `${role} ${may.flatMap((m) => m.actions)}`),
    ]);
  expect(find(SAID, "  ", [])).toBe(SAID);
  expect(names("pag")).toEqual([
    ["Page", "admin read,update,delete", "guest read"],
  ]);
  // Not Page, whose condition only names it.
  expect(names("TEAM")).toEqual([["Team", "admin read,delete"]]);
  expect(names("delete")).toEqual([
    ["Page", "admin update,delete"],
    ["Team", "admin read,delete"],
  ]);
  expect(names("guest page")).toEqual([["Page", "guest read"]]);
  expect(names("draft")).toEqual([["Draft"]]);
  expect(names("guest delete")).toEqual([]);
});

test("a role is found with what everyone may do, which it is not said to", () => {
  const said: typeof SAID = [
    {
      model: "Booking",
      who: [
        ["Everyone", [may("read"), may("create")]],
        ["provider", [may("update")]],
      ],
    },
    { model: "Review", who: [["Everyone", [may("read")]]] },
  ];
  const names = (sought: string) =>
    find(said, sought, ["provider", "customer"]).map(({ model, who }) => [
      model,
      ...who.map(([role, may]) => `${role} ${may.flatMap((m) => m.actions)}`),
    ]);
  expect(names("booking provider")).toEqual([
    ["Booking", "Everyone read,create", "provider update"],
  ]);
  expect(names("booking provider read")).toEqual([
    ["Booking", "Everyone read"],
  ]);
  expect(names("customer")).toEqual([
    ["Booking", "Everyone read,create"],
    ["Review", "Everyone read"],
  ]);
  expect(names("everyone create")).toEqual([["Booking", "Everyone create"]]);
  // No one role is both.
  expect(names("provider customer")).toEqual([]);
  expect(names("nurse")).toEqual([]);
});

test("a role is not found with what it is forbidden, which the page says", async () => {
  const said: typeof SAID = [
    {
      model: "Booking",
      who: [
        ["Everyone", [{ ...may("read"), except: ["provider"] }, may("create")]],
      ],
    },
  ];
  const roles = ["provider", "customer"];
  expect(find(said, "booking provider read", roles)).toEqual([]);
  expect(find(said, "booking customer read", roles)).toHaveLength(1);
  expect(find(said, "booking provider", roles)[0].who).toEqual([
    ["Everyone", [may("create")]],
  ]);
  found.said = said;
  show();
  await screen.findByText("except provider");
});

test("the page shows only what is sought, and / goes there", async () => {
  found.said = SAID;
  show();
  await screen.findByRole("region", { name: "Team" });
  await userEvent.keyboard("/guest");
  expect(screen.getByRole("searchbox")).toBe(document.activeElement);
  expect(screen.getAllByRole("region")).toHaveLength(1);
  screen.getByText("1 of 3 models");
  await userEvent.type(screen.getByRole("searchbox"), " delete");
  screen.getByText("None is like that");
  expect(screen.queryByRole("region")).toBeNull();
  await userEvent.clear(screen.getByRole("searchbox"));
  expect(screen.getAllByRole("region")).toHaveLength(3);
});

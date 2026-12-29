import { NavigationProvider } from "@atom/ui/navigation";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { columns, Who } from "./access-who";

const found = vi.hoisted(() => ({ status: [] as string[] }));
vi.mock("./server", () => ({
  ask: async (path: string) =>
    ({
      "/matrix": { roles: [], cells: [], said: [] },
      "/checks": { findings: found.status.map((status) => ({ status })) },
      "/tests": { ok: [true] },
    })[path],
}));

afterEach(cleanup);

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
  const link = await screen.findByRole("link", { name: /checks? hold/ });
  expect(link.textContent).toBe(says);
  expect(link.querySelector("svg")?.getAttribute("class")).toContain(color);
});

test("a short model leaves no gap beside a long one", () => {
  const model = (model: string, rules: number, when: string | null = null) => ({
    model,
    who: [
      ["member", Array(rules).fill({ when, actions: ["read"] })],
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

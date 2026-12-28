import { NavigationProvider } from "@atom/ui/navigation";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Who } from "./access-who";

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

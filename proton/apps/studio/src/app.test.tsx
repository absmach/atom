import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

const at = vi.hoisted(() => ({ search: "", ui: {} as object }));
vi.mock("@atom/ui/navigation", () => ({
  useNavigation: () => ({ search: new URLSearchParams(at.search) }),
}));
vi.mock("./server", () => ({ ask: async () => at.ui }));
vi.mock("./ui/look", () => ({ Look: () => <p>the look</p> }));
vi.mock("./ui/canvas", () => ({ Canvas: () => <p>the screens</p> }));
vi.mock("./run", () => ({ Running: () => <p>the run</p> }));

import { AppTab } from "./app";
import type { Project } from "./project";

afterEach(cleanup);

async function open(search: string, dev: string, more = {}) {
  cleanup();
  at.search = search;
  at.ui = { settings: { dev }, ideas: { making: false, ...more } };
  render(
    <QueryClientProvider client={new QueryClient()}>
      <AppTab project={{ skips_ui: false, ...more } as unknown as Project} />
    </QueryClientProvider>,
  );
  return (await screen.findByText(/^the /)).textContent;
}

it("opens on the screens, and on the look until there are some", async () => {
  expect(await open("", "")).toBe("the look");
  expect(await open("", "npm run dev", { making: true })).toBe("the look");
  expect(await open("", "npm run dev")).toBe("the screens");
  // Asked for by name, whatever there is.
  expect(await open("view=look", "npm run dev")).toBe("the look");
  expect(await open("view=screens", "npm run dev", { making: true })).toBe(
    "the screens",
  );
  expect(await open("view=check", "npm run dev")).toBe("the screens");
});

it("opens on the run for an app without a UI of its own", async () => {
  expect(await open("", "", { skips_ui: true })).toBe("the run");
  expect(await open("view=look", "", { skips_ui: true })).toBe("the look");
});

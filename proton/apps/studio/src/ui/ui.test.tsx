import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

const at = vi.hoisted(() => ({ search: "", ui: {} as object }));
vi.mock("@atom/ui/navigation", () => ({
  useNavigation: () => ({ search: new URLSearchParams(at.search) }),
  Link: (props: object) => <a {...props} />,
}));
vi.mock("../server", () => ({ ask: async () => at.ui }));
vi.mock("./look", () => ({ Look: () => <p>the look</p> }));
vi.mock("./canvas", () => ({ Canvas: () => <p>the canvas</p> }));

import { UiTab } from "./ui";

afterEach(cleanup);

async function open(search: string, dev: string, making = false) {
  at.search = search;
  at.ui = { settings: { dev }, ideas: { making } };
  render(
    <QueryClientProvider client={new QueryClient()}>
      <UiTab />
    </QueryClientProvider>,
  );
  const shown = await screen.findByText(/^the (look|canvas)$/);
  const tabs = screen.queryAllByRole("link").map((l) => l.textContent);
  return [shown.textContent, ...tabs];
}

it("asks for the look until there is a UI, then opens on the canvas", async () => {
  expect(await open("", "")).toEqual(["the look", "Look", "Canvas"]);
  cleanup();
  expect(await open("", "npm run dev", true)).toEqual([
    "the look",
    "Look",
    "Canvas",
  ]);
  cleanup();
  expect(await open("", "npm run dev")).toEqual(["the canvas"]);
  cleanup();
  // To have it made anew, by a link there.
  expect(await open("view=look", "npm run dev")).toEqual(["the look"]);
});

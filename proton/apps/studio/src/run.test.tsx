import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import type { Project } from "./project";

const person = (name: string, role: string) => ({
  identifier: `${name.toLowerCase()}@example.com`,
  name,
  tenants: [{ id: "t", name: "Kitchen", roles: [role] }],
});
const kept = vi.hoisted(() => ({ view: {} as { person?: string } }));
vi.mock("./view", () => ({
  view: () => kept.view,
  loadView: async () => kept.view,
  keepView: (change: object) => Object.assign(kept.view, change),
}));
vi.mock("./data", () => ({ Reset: () => null }));
vi.mock("./server", () => ({
  ask: async (path: string) =>
    path.startsWith("/run/log")
      ? { first: 0, at: 0, lines: ["Atom is ready"] }
      : {
          on: true,
          up: true,
          password: "secret",
          links: ["ana", "ben"].map((n) => ({
            app: `#app-${n}`,
            console: `#console-${n}`,
          })),
          heard: {
            state: { running: "http://127.0.0.1:1" },
            console: { ready: "x" },
            web: { ready: "http://127.0.0.1:2" },
            compose: "taken",
            services: [],
            no_services: null,
            people: [person("Ana", "admin"), person("Ben", "member")],
            seen: null,
            database: "SQLite",
          },
        },
}));

import { RunTab } from "./run";

afterEach(cleanup);

const open = async () => {
  cleanup();
  render(
    <QueryClientProvider client={new QueryClient()}>
      <RunTab project={{ database: "sqlite" } as unknown as Project} />
    </QueryClientProvider>,
  );
  await screen.findByText("Ana");
  await screen.findByText("Atom is ready");
  return screen
    .getAllByRole("listitem")
    .map((li) => within(li).getByText(/^(Ana|Ben)$/).textContent);
};

it("shows the state, the people and the log, the last seen as first", async () => {
  expect(await open()).toEqual(["Ana", "Ben"]);
  expect(screen.getByRole("heading", { name: "Running" })).toBeTruthy();
  const ben = screen.getByTitle("Open the app as Ben");
  expect(ben.getAttribute("href")).toBe("#app-ben");
  await userEvent.click(ben);
  expect(kept.view.person).toBe("ben@example.com");
  expect(await open()).toEqual(["Ben", "Ana"]);
});

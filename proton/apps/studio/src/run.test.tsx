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
const now = vi.hoisted(() => ({ up: true, more: 0 }));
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
      ? { first: 0, at: 0, lines: ["Atom is ready", "npm error"] }
      : {
          on: true,
          up: now.up,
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
            people: [
              person("Ana", "admin"),
              person("Ben", "member"),
              ...Array.from({ length: now.more }, (_, i) =>
                person(`Cook ${i}`, "cook"),
              ),
            ],
            seen: null,
            database: "SQLite",
          },
        },
}));

import { RunTab } from "./run";

afterEach(() => {
  cleanup();
  now.up = true;
  now.more = 0;
});

const show = (client = new QueryClient()) =>
  render(
    <QueryClientProvider client={client}>
      <RunTab project={{ database: "sqlite" } as unknown as Project} />
    </QueryClientProvider>,
  );

const open = async () => {
  cleanup();
  show();
  await screen.findByText("Ana");
  return screen
    .getAllByRole("listitem")
    .map((li) => within(li).getByText(/^(Ana|Ben)$/).textContent);
};

it("shows the state and the users, the last seen as first", async () => {
  expect(await open()).toEqual(["Ana", "Ben"]);
  expect(screen.getByRole("heading", { name: "Running" })).toBeTruthy();
  const ben = screen.getByTitle("Open the app as Ben");
  expect(ben.getAttribute("href")).toBe("#app-ben");
  await userEvent.click(ben);
  expect(kept.view.person).toBe("ben@example.com");
  expect(await open()).toEqual(["Ben", "Ana"]);
});

it("has the logs in a tab of their own, which says when there are errors", async () => {
  await open();
  expect(screen.queryByRole("log")).toBeNull();
  await userEvent.click(await screen.findByRole("tab", { name: /1 error/ }));
  expect(screen.getByRole("log").textContent).toContain("Atom is ready");
  expect(screen.queryByText("Ana")).toBeNull();
});

it("keeps what was sought in a tab while the other is open", async () => {
  await open();
  const tab = (name: RegExp) =>
    userEvent.click(screen.getByRole("tab", { name }));
  await tab(/Logs/);
  await userEvent.type(screen.getByLabelText("Find in the log"), "npm");
  await tab(/Users/);
  await tab(/Logs/);
  expect(screen.getByLabelText("Find in the log")).toHaveProperty(
    "value",
    "npm",
  );
  expect(screen.getByRole("log").textContent).toBe("npm error");
});

it("lets a search be cleared when a restart left few users", async () => {
  now.more = 10;
  const client = new QueryClient();
  show(client);
  await userEvent.type(await screen.findByLabelText("Find someone"), "cook 9");
  now.more = 0;
  await client.invalidateQueries();
  await screen.findByText("Nobody here is like that.");
  await userEvent.clear(screen.getByLabelText("Find someone"));
  await screen.findByText("Ana");
});

it("shows the logs until the app is up", async () => {
  now.up = false;
  show();
  await screen.findByRole("log");
  const users = screen.getByRole("tab", { name: "Users" });
  expect(users.hasAttribute("disabled")).toBe(true);
});

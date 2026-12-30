import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

const said = vi.hoisted(() => ({
  state: {} as object,
  apps: [] as object[],
  asked: [] as [string, unknown][],
}));
vi.mock("./server", () => ({
  ask: async (
    path: string,
    { body, method }: { body?: unknown; method?: string } = {},
  ) => {
    if (body || method) said.asked.push([path, body ?? method]);
    if (path === "/cloud") return said.state;
    if (path === "/cloud/apps") return said.apps;
    return { address: "http://localhost:9000/atom/oauth/authorize?x=1" };
  },
}));

import { SaveCode } from "./save-code";

const cloud = "http://localhost:9000";
const remote = { name: "origin", cloud, workspace: "acme", app: "booking" };
const show = (code: object, more: object = {}) => {
  said.state = {
    address: cloud,
    signing: null,
    failed: null,
    ...more,
    code: {
      cloud,
      name: "Ana",
      repository: true,
      within: null,
      branch: "main",
      remote,
      changes: [],
      changed: 0,
      last: null,
      ahead: 0,
      behind: 0,
      ...code,
    },
  };
  render(
    <QueryClientProvider client={new QueryClient()}>
      <SaveCode />
    </QueryClientProvider>,
  );
};
const press = (name: string | RegExp) =>
  fireEvent.click(screen.getByRole("button", { name }));
const asked = (...calls: [string, unknown][]) =>
  vi.waitFor(() => expect(said.asked).toEqual(calls));

afterEach(() => {
  cleanup();
  said.asked.length = 0;
});

it("signs in in the browser, with a link where the page did not open", async () => {
  const open = vi.spyOn(window, "open").mockReturnValue(null);
  show({ cloud: null, repository: false }, { failed: "you said no" });
  expect(await screen.findByText("you said no")).toBeTruthy();
  press("Sign in");
  await asked(["/cloud/login", { url: cloud }]);
  await vi.waitFor(() => expect(open).toHaveBeenCalled());
  cleanup();
  show({ cloud: null }, { signing: `${cloud}/x` });
  const link = await screen.findByRole("link", { name: /Open the page/ });
  expect(link.getAttribute("href")).toBe(`${cloud}/x`);
});

it("connects the project to an app that is there, or to a new one", async () => {
  const app = { name: "Booking", slug: "booking", may_push: true };
  const read = { name: "Shop", slug: "shop", may_push: false };
  said.apps = [{ name: "acme", may_add: true, apps: [app, read] }];
  show({ remote: null });
  fireEvent.click(await screen.findByRole("button", { name: /acme\/booking/ }));
  expect(screen.queryByText(/acme\/shop/)).toBeNull();
  await asked(["/cloud/connect", { workspace: "acme", app: "booking" }]);
  const name = screen.getByLabelText("Name of a new app");
  fireEvent.change(name, { target: { value: "Café Bar" } });
  const address = screen.getByLabelText("Its web address") as HTMLInputElement;
  expect(address.value).toBe("cafe-bar");
  fireEvent.change(address, { target: { value: "bar" } });
  await vi.waitFor(() => press("Add to acme"));
  await vi.waitFor(() =>
    expect(said.asked[1]).toEqual([
      "/cloud/connect",
      { workspace: "acme", app: "bar", name: "Café Bar" },
    ]),
  );
});

it("commits what the person left in, and pushes it", async () => {
  const changes = [
    { path: "a.cedar", how: "changed" },
    { path: "b.toml", how: "new" },
  ];
  show({ changes, changed: 2 });
  const message = await screen.findByLabelText("What changed");
  const both = screen.getByRole("button", { name: "Commit and push" });
  expect((both as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole("checkbox", { name: /b\.toml/ }));
  fireEvent.change(message, { target: { value: "Let members cancel" } });
  press("Commit and push");
  await asked(
    ["/cloud/commit", { message: "Let members cancel", files: ["a.cedar"] }],
    ["/cloud/push", "POST"],
  );
});

it("only commits without an app, and pushes what waits with one", async () => {
  const changes = [{ path: "a", how: "new" }];
  show({ cloud: null, remote: null, changes, changed: 1, ahead: 2 });
  await screen.findByRole("button", { name: "Commit" });
  expect(screen.queryByRole("button", { name: /[Pp]ush/ })).toBeNull();
  cleanup();
  show({ ahead: 2 });
  fireEvent.click(
    await screen.findByRole("button", { name: "Push 2 commits" }),
  );
  await asked(["/cloud/push", "POST"]);
});

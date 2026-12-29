import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Project } from "./project";
import { ProjectMenu } from "./projects";

const asked: unknown[] = [];
let stops: string[] = [];

vi.mock("./server", () => ({
  ask: async (
    _: string,
    how?: { body: { sure?: boolean; beside?: boolean } },
  ) => {
    if (!how)
      return {
        windows: true,
        recent: [{ dir: "/w/shop", label: "shop · /w" }],
      };
    asked.push(how.body);
    return { stops: how.body.sure || how.body.beside ? [] : stops };
  },
}));

beforeEach(() => {
  asked.length = 0;
  stops = [];
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ProjectMenu project={{ name: "app", dir: "/w/app" } as Project} />
    </QueryClientProvider>,
  );
});
afterEach(cleanup);

const pick = async (name: string) => {
  await userEvent.click(await screen.findByRole("button", { name: "app" }));
  await userEvent.click(await screen.findByRole("menuitem", { name }));
};

it("goes to another project at once when nothing works here", async () => {
  await pick("shop · /w");
  expect(asked).toEqual([{ dir: "/w/shop", beside: false }]);
  expect(screen.queryByRole("alertdialog")).toBeNull();
});

it("says what stops, and leaves only when told to", async () => {
  stops = ["app", "agent"];
  await pick("shop · /w");
  const dialog = within(await screen.findByRole("alertdialog"));
  dialog.getByText(/The app that runs stops. The agent stops/);
  expect(asked).toHaveLength(1);
  await userEvent.click(dialog.getByRole("button", { name: "Leave" }));
  expect(asked[1]).toEqual({ dir: "/w/shop", sure: true });
  expect(screen.queryByRole("alertdialog")).toBeNull();
});

it("starts a new project, and still does once told to leave", async () => {
  stops = ["app"];
  await pick("New project…");
  const dialog = within(await screen.findByRole("alertdialog"));
  await userEvent.click(dialog.getByRole("button", { name: "Leave" }));
  expect(asked).toEqual([
    { new: true, beside: false },
    { new: true, sure: true },
  ]);
});

it("lets the person choose a folder to open", async () => {
  await pick("Open a folder…");
  expect(asked).toEqual([{ beside: false }]);
});

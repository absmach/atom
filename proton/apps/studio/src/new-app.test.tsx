import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";

const said = vi.hoisted(() => ({
  asked: [] as string[],
  taken: () => {},
}));
vi.mock("sonner", () => ({ toast: { error: vi.fn() } }));
vi.mock("./agent-context", () => ({
  useAgents: () => ({
    picked: "claude",
    chosen: { kind: "claude" },
    installed: [],
  }),
}));
vi.mock("./server", () => ({
  send: () =>
    new Promise((done) => {
      said.taken = () => done({ ok: true });
    }),
}));
vi.mock("./wizard", () => ({
  useKeep: () => async (path: string) => said.asked.push(path),
  useNewApp: () => ({
    data: {
      wizard: {
        stage: "about",
        about: "Bookings",
        files: [],
        notes: [],
        questions: [],
      },
    },
  }),
}));

import { NewApp } from "./new-app";

it("asks the agent only once the documents are there, on another tab too", async () => {
  const client = new QueryClient();
  const show = () =>
    render(
      <QueryClientProvider client={client}>
        <NewApp />
      </QueryClientProvider>,
    ).container;
  const submit = (page: HTMLElement) =>
    page.querySelector("button[type=submit]") as HTMLButtonElement;
  let page = show();
  expect(submit(page).disabled).toBe(false);
  fireEvent.drop(page.querySelector("form") as HTMLFormElement, {
    dataTransfer: { files: [new File(["x"], "brief.md")] },
  });
  await waitFor(() => expect(submit(page).disabled).toBe(true));
  cleanup();
  page = show();
  expect(submit(page).disabled).toBe(true);
  fireEvent.submit(page.querySelector("form") as HTMLFormElement);
  expect(said.asked).toEqual(["/new-app"]);
  said.taken();
  await waitFor(() => expect(submit(page).disabled).toBe(false));
});

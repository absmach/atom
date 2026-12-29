import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, test, vi } from "vitest";
import { useNews } from "./project";
import { BeforeRelease } from "./release";
import type { News } from "./server";

const server = vi.hoisted(() => ({
  ask: vi.fn(),
  tell: (_: unknown) => {},
}));
vi.mock("./server", () => ({
  ask: server.ask,
  listen: (hear: (news: unknown) => void) => {
    server.tell = hear;
  },
}));

function Page() {
  useNews();
  return <BeforeRelease />;
}

test("a verdict is gone once the project or the revision is another", async () => {
  const none = { access: [], review: [], tables: [], not_run: [], checks: [] };
  const more = { operations: [], settings: [], contract: [], blocked: [] };
  server.ask.mockResolvedValue({
    ready: true,
    on: "sqlite",
    base: "abc",
    ...none,
    ...more,
  });
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Page />
    </QueryClientProvider>,
  );
  const check = () => userEvent.click(screen.getByRole("button"));
  const ready = () => screen.queryByText("Ready to go out on SQLite");

  await check();
  await waitFor(() => expect(ready()).toBeTruthy());
  act(() => server.tell({ what: "notes" } as News));
  expect(ready()).toBeTruthy();
  act(() => server.tell({ what: "project" } as News));
  await waitFor(() => expect(ready()).toBeNull());
  expect(screen.getByRole("status").textContent).toMatch(/project changed/);
  expect(server.ask).toHaveBeenCalledTimes(1);

  await check();
  await waitFor(() => expect(ready()).toBeTruthy());
  await userEvent.type(screen.getByRole("textbox"), "2");
  expect(ready()).toBeNull();
  // Of another revision nothing was asked yet.
  expect(screen.queryByRole("status")).toBeNull();
});

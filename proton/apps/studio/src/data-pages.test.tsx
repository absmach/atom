import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import { IndexAdvice } from "./data-pages";

const server = vi.hoisted(() => ({ ask: vi.fn() }));
vi.mock("./server", async (real) => ({
  ...(await real<typeof import("./server")>()),
  ask: server.ask,
}));

afterEach(cleanup);

test("an index is added for a reference, and one that another covers is taken out", async () => {
  const data = {
    advice: [],
    references: [
      { model: "Comment", fields: ["author"], reason: "no index", has: null },
    ],
    covered: [
      { model: "Favorite", fields: ["person"], by: ["person", "page"] },
    ],
    unindexed_names: [],
  };
  server.ask.mockImplementation(async (path: string) =>
    path === "/data" ? data : path === "/database/plans" ? [] : null,
  );
  render(
    <QueryClientProvider client={new QueryClient()}>
      <IndexAdvice />
    </QueryClientProvider>,
  );
  const act = async (index: string, name: string) => {
    const row = (await screen.findByText(index)).closest("li");
    await userEvent.click(
      within(row as HTMLElement).getByRole("button", { name }),
    );
  };
  await act("Comment (author)", "Add to the model");
  expect(server.ask).toHaveBeenCalledWith("/design", {
    body: { do: "set_index", model: "Comment", fields: ["author"], on: true },
  });
  screen.getByText("The index on person, page does the same.");
  await act("Favorite (person)", "Remove from the model");
  expect(server.ask).toHaveBeenCalledWith("/design", {
    body: { do: "set_index", model: "Favorite", fields: ["person"], on: false },
  });
});

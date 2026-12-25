import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const said = vi.hoisted(() => ({ ask: vi.fn() }));
vi.mock("./server", () => ({ ask: said.ask }));

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { type Left, LeftTasks, Outside, TELL } from "./tasks";

beforeEach(() => said.ask.mockResolvedValue(null));
afterEach(() => {
  cleanup();
  said.ask.mockReset();
});

function shown(...tasks: Partial<Left>[]) {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <LeftTasks
        connected={false}
        tasks={tasks.map((t, i) => ({
          id: i + 1,
          said: `Task ${i + 1}`,
          state: "open",
          report: "",
          ...t,
        }))}
      />
    </QueryClientProvider>,
  );
}

it("says what to tell the agent only while a task waits for one", () => {
  shown({ state: "taken" }, { state: "done", report: "Made it shorter" });
  expect(screen.queryByText(TELL)).toBeNull();
  expect(screen.getByText("Made it shorter")).toBeTruthy();
  cleanup();
  shown({});
  expect(screen.getByText(TELL)).toBeTruthy();
});

it("names the agents that are connected, and counts those alike", () => {
  render(<Outside names={["Claude Code", "Claude Code", "Codex"]} />);
  expect(screen.getByText("Connected: 2 × Claude Code, Codex")).toBeTruthy();
  cleanup();
  render(<Outside names={[]} />);
  expect(screen.getByText(/^No agent is connected/)).toBeTruthy();
});

it("asks again for one that was taken, and takes one back", async () => {
  shown({}, { state: "taken" });
  await userEvent.click(screen.getByRole("button", { name: "Ask again" }));
  expect(said.ask).toHaveBeenLastCalledWith("/tasks/2", { method: "PUT" });
  await userEvent.click(screen.getByRole("button", { name: "Remove: Task 1" }));
  expect(said.ask).toHaveBeenLastCalledWith("/tasks/1", { method: "DELETE" });
});

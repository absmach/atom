import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Tests } from "./access-tests";

const calls = vi.hoisted(() => ({
  data: {
    results: [
      {
        call: { caller: "a", operation: "save", id: 1 },
        answer: "done",
        wrong: [],
      },
    ],
  },
  isFetching: false,
  error: null as Error | null,
}));
vi.mock("./embedded", () => ({ useEmbedded: () => false }));
vi.mock("./access-rules", () => ({
  useRules: (name: string) =>
    name === "tests"
      ? {
          data: {
            ok: [],
            failing: 0,
            callers: [],
            calls: 2,
            run: { results: [], lists: [], listed: [] },
          },
        }
      : calls,
  Failure: ({ error }: { error: Error }) => <p>{error.message}</p>,
}));
afterEach(cleanup);
test("only a complete, current set of operation calls can pass", () => {
  const view = render(<Tests />);
  expect(screen.getByText(/1 of 2 results/)).toBeTruthy();
  calls.data.results.push(calls.data.results[0]);
  view.rerender(<Tests />);
  expect(screen.getByText("2 pass")).toBeTruthy();
  calls.isFetching = true;
  view.rerender(<Tests />);
  expect(screen.queryByText("2 pass")).toBeNull();
  calls.isFetching = false;
  calls.error = new Error("Docker unavailable");
  view.rerender(<Tests />);
  expect(screen.getByText("Docker unavailable")).toBeTruthy();
  expect(screen.queryByText("2 pass")).toBeNull();
});

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

const said = vi.hoisted(() => ({
  answer: {} as object,
  asked: [] as [string, unknown][],
  request: vi.fn(async () => true),
}));
vi.mock("./agent-context", () => ({
  useAgents: () => ({ request: said.request }),
}));
vi.mock("./server", () => ({
  ask: async (path: string, { body }: { body?: unknown }) => {
    if (body) said.asked.push([path, body]);
    return said.answer;
  },
}));

import { Changes } from "./access-changes";

afterEach(() => {
  cleanup();
  said.asked.length = 0;
});

const changes = (answer: object) => {
  said.answer = answer;
  render(
    <QueryClientProvider client={new QueryClient()}>
      <Changes />
    </QueryClientProvider>,
  );
};

it("accepts what it showed, and nothing else", async () => {
  const held = [{ text: "access to Item widened" }, { text: "1 test is gone" }];
  changes({ working: false, review: { id: "a1", since: 5, held } });
  expect(await screen.findByText("Access to Item widened")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Accept all 2" }));
  await vi.waitFor(() =>
    expect(said.asked).toEqual([["/review/accept", { id: "a1" }]]),
  );
  fireEvent.click(
    screen.getByRole("button", { name: "Have the agent put it back" }),
  );
  expect(said.request).toHaveBeenCalledWith({ task: "put_back" });
});

it("offers nothing to accept while an agent is at work", async () => {
  changes({ working: true, review: null });
  expect(await screen.findByText(/An agent is at work/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: /Accept/ })).toBeNull();
});

it("says what is in the way of a release, once asked", async () => {
  changes({ working: false, review: { id: "a1", since: 5, held: [] } });
  await screen.findByText(/Nobody may do more/);
  said.answer = {
    base: "0123456789abcdef",
    ready: false,
    blocked: ["access tests: 1 test fails"],
    access: [],
    review: [{ text: "access to Item widened" }],
    approved: false,
    tables: [],
    operations: ["Item.reserve"],
    settings: ["`APP_MOST` is 50 where nothing sets it, and was 5"],
    contract: [{ text: "Item.name is gone", breaks: true }],
    checks: [],
    not_run: [],
  };
  fireEvent.click(screen.getByRole("button", { name: "Check" }));
  expect(await screen.findByText("Not ready")).toBeTruthy();
  expect(screen.getByText("access tests: 1 test fails")).toBeTruthy();
  expect(screen.getByText(/may break a client/)).toBeTruthy();
  expect(screen.getByText(/`APP_MOST` is 50/)).toBeTruthy();
  expect(
    screen.getByText("proton release --base 0123456789ab --approve"),
  ).toBeTruthy();
});

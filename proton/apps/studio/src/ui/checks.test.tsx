import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { Ui } from "./ui";

vi.mock("../agent-context", () => ({
  useAgents: () => ({ agents: "none" }),
}));
vi.mock("../ask-agent", () => ({
  AskAgent: ({ children }: { children: React.ReactNode }) => (
    <button type="button">{children}</button>
  ),
}));
vi.mock("../work", () => ({
  useWork: () => ({ isPending: false, mutate: vi.fn() }),
}));

import { Checks } from "./checks";

afterEach(cleanup);

const IDS = ["orders", "order", "tags"];
/** Each screen's standing, in order; the wrong ones have a problem. */
const show = (stands: string[], checking: string | null = null) => {
  const screens = IDS.map((id) => ({ id, title: id, roles: ["admin"] }));
  const wrong = IDS.filter((_, i) => stands[i] === "wrong");
  const ui = {
    plan: screens,
    suggested: screens,
    found: [],
    blind: [],
    sign_in: "sign-in",
    checking,
    made: IDS.map((name, i) => ({
      name,
      stands: stands[i] === "wrong" ? "invalid" : stands[i],
      why: stands[i] === "stale" ? [] : ["x"],
    })),
    report: wrong.map((screen) => ({
      screen,
      role: "admin",
      person: "Ada",
      path: "/",
      problems: ["x"],
      notes: [],
      picture: null,
    })),
  } as unknown as Ui;
  render(<Checks ui={ui} onShow={vi.fn()} onClose={vi.fn()} />);
  return screen.getByRole("heading", { level: 2 }).textContent;
};

it("says what is wrong, and only once that the UI changed since", () => {
  expect(show(["stale", "wrong", "stale"])).toBe("1 screen has a problem");
  screen.getByText("The UI changed since 2 screens were checked.");
  expect(screen.getAllByLabelText("Held before the last change")).toHaveLength(
    2,
  );
  screen.getByRole("button", { name: "Have the agent fix it" });
});

it("does not call screens fine that only held before the last change", () => {
  expect(show(["stale", "valid", "stale"])).toBe(
    "Changed since the last check",
  );
  // Said once.
  expect(screen.queryByText(/^The UI changed since/)).toBeNull();
  expect(screen.queryByText("Have the agent fix it")).toBeNull();
  cleanup();
  expect(show(["valid", "valid", "valid"])).toBe("No problem found");
});

it("counts screens that were not opened, or not as each role", () => {
  expect(show(["missing", "invalid", "valid"])).toBe(
    "2 screens not checked yet",
  );
  expect(screen.queryByText(/changed since/)).toBeNull();
});

it("says nothing of earlier checks while one runs", () => {
  for (const stands of [
    ["valid", "valid", "valid"],
    ["wrong", "stale", "missing"],
  ]) {
    expect(show(stands, "orders as Ada")).toBe("Checking…");
    expect(screen.queryByText(/changed since/)).toBeNull();
    expect(screen.queryByText("Have the agent fix it")).toBeNull();
    cleanup();
  }
});

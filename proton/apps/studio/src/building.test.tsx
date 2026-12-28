import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

const said = vi.hoisted(() => ({
  stage: "building",
  navigate: vi.fn(),
}));
vi.mock("@atom/ui/navigation", () => ({
  useNavigation: () => ({ navigate: said.navigate }),
}));
vi.mock("./agent-context", () => ({ useAgents: () => ({}) }));
vi.mock("./wizard", () => ({
  useNewApp: () => ({ data: { wizard: { stage: said.stage } } }),
}));

import { useBuilt } from "./building";
import { Parts } from "./parts";
import type { Part } from "./wizard";

afterEach(() => {
  cleanup();
  said.navigate.mockClear();
});

function Built() {
  useBuilt();
  return null;
}

it("goes on when Studio says the app is built, and only then", () => {
  said.stage = "building";
  const { rerender } = render(<Built />);
  rerender(<Built />);
  // Back to the plan is not built.
  said.stage = "plan";
  rerender(<Built />);
  expect(said.navigate).not.toHaveBeenCalled();
  said.stage = "building";
  rerender(<Built />);
  said.stage = "done";
  rerender(<Built />);
  rerender(<Built />);
  expect(said.navigate).toHaveBeenCalledExactlyOnceWith("/app");
});

it("stays where it is on an app that was built before", () => {
  said.stage = "done";
  render(<Built />);
  expect(said.navigate).not.toHaveBeenCalled();
});

it("says of each part whether it holds, and why it does not", () => {
  const parts: Part[] = [
    { name: "Records", stands: "valid", why: [] },
    { name: "Access tests", stands: "invalid", why: ["2 tests fail"] },
    { name: "Demo data", stands: "missing", why: [] },
  ];
  render(<Parts parts={parts} working={false} />);
  const all = screen.getAllByRole("listitem").map((li) => li.textContent);
  expect(all).toEqual(["Records", "Access tests2 tests fail", "Demo data"]);
  expect(screen.getAllByLabelText("Holds")).toHaveLength(1);
  expect(screen.getAllByLabelText("Does not hold yet")).toHaveLength(1);
  expect(screen.getAllByLabelText("Not yet")).toHaveLength(1);
});

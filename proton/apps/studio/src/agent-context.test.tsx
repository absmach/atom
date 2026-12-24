import { expect, it } from "vitest";
import { goesOn } from "./agent-context";
import type { Turn } from "./turns";

it("goes on with the last conversation of the same agent, unless undone", () => {
  const turn = (more: Partial<Turn["turn"]>): Turn => ({
    turn: {
      id: 4,
      agent: "pi",
      prompt: "",
      conversation: "s1",
      status: { ended: "done" },
      held: [],
      ...more,
    },
    events: [],
  });
  const of = (t: Turn) => ({ working: false, waiting: null, turns: [t] });
  expect(goesOn(of(turn({})), "pi")).toBe(4);
  expect(goesOn(of(turn({})), "codex")).toBeNull();
  expect(goesOn(of(turn({ status: "undone" })), "pi")).toBeNull();
  expect(goesOn(of(turn({ conversation: null })), "pi")).toBeNull();
  expect(goesOn(undefined, "pi")).toBeNull();
});

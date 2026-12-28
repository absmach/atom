import { expect, it } from "vitest";
import { now, steps, type TurnEvent } from "./turns";

it("shows tools used in a row as one step, and only checks that found something", () => {
  const events: TurnEvent[] = [
    { event: "started" },
    { event: "text", text: "Looking" },
    { event: "tool", id: "1", name: "read", about: "schema/app.cedar" },
    { event: "tool_end", id: "1", ok: true, output: "" },
    { event: "tool", id: "2", name: "bash", about: "false" },
    { event: "tool_end", id: "2", ok: false, output: "" },
    { event: "checking" },
    {
      event: "checked",
      problems: ["it does not compile"],
      before: 0,
      held: [],
    },
    { event: "repair", round: 1 },
  ];
  expect(now(events)).toBe("Repairing what the checks found…");
  expect(steps(events)).toEqual([
    { is: "text", text: "Looking" },
    {
      is: "tools",
      tools: [
        { id: "1", text: "read schema/app.cedar", ok: true },
        { id: "2", text: "bash false", ok: false },
      ],
    },
    { is: "problems", problems: ["it does not compile"] },
  ]);
  const good: TurnEvent = {
    event: "checked",
    problems: [],
    before: 0,
    held: [],
  };
  expect(steps([good])).toEqual([]);
  // What an agent both answers and fails with is said once.
  const limit = "You've hit your limit";
  const failed: TurnEvent[] = [
    { event: "text", text: limit },
    { event: "failure", message: limit },
  ];
  expect(steps(failed)).toEqual([{ is: "failure", text: limit }]);
});

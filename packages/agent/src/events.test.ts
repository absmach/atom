import { expect, test } from "vitest";
import {
  type AgentEvent,
  conversation,
  read,
  type Turn,
  waits,
} from "./events";

test("a turn reads as steps, files and what it took", () => {
  const events: AgentEvent[] = [
    { event: "started", turn: 1, agent: "pi" },
    { event: "text", text: "I look." },
    { event: "tool", id: "a", name: "bash", about: "ls" },
    { event: "usage", input: 10, output: 2, cost: null },
    { event: "tool_end", id: "a", ok: false, output: "no" },
    { event: "file", path: "x", change: "added" },
    { event: "checking" },
    { event: "checked", problems: ["p"], before: 0, held: [] },
    { event: "repair", round: 1 },
    { event: "usage", input: 5, output: 1, cost: 0.5 },
    { event: "file", path: "x", change: "changed" },
    { event: "checking" },
  ];
  const turn = read(events);
  expect(turn.steps.map((s) => s.kind)).toEqual([
    "text",
    "tool",
    "checks",
    "repair",
    "checks",
  ]);
  expect(turn.steps[1]).toMatchObject({ end: { ok: false } });
  expect(turn.steps[2]).toMatchObject({ result: { problems: ["p"] } });
  expect(turn.steps[4]).toEqual({ kind: "checks" });
  expect(turn.files).toEqual([["x", "changed"]]);
  expect(turn.used).toEqual({ input: 15, output: 3, cost: 0.5 });
});

test("a conversation is the turns that went on from one another", () => {
  const turn = (id: number, after: number | null) => ({ id, after }) as Turn;
  const turns = [turn(4, 2), turn(3, null), turn(2, 1), turn(1, null)];
  expect(conversation(turns, turns[0]).map((t) => t.id)).toEqual([1, 2, 4]);
  expect(conversation(turns, undefined)).toEqual([]);
});

test("a person answers for what a turn holds, however it ended, and for one that died", () => {
  const turn = (
    status: Turn["status"],
    held: string[] = [],
    accepted = false,
  ): Turn => ({
    id: 1,
    agent: "pi",
    model: null,
    prompt: "",
    after: null,
    status,
    began: 0,
    ended: null,
    held,
    accepted,
  });
  expect(waits(turn({ ended: "done" }))).toBe(false);
  expect(waits(turn({ ended: "waiting" }, ["wider"]))).toBe(true);
  expect(waits(turn({ ended: "failing" }, ["wider"]))).toBe(true);
  expect(waits(turn({ ended: "stopped" }, ["wider"]))).toBe(true);
  expect(waits(turn({ ended: "failing" }, ["wider"], true))).toBe(false);
  expect(waits(turn("interrupted"))).toBe(true);
  expect(waits(turn("interrupted", [], true))).toBe(false);
  expect(waits(turn("recovered"))).toBe(false);
});

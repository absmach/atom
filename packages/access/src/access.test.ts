import { expect, it } from "vitest";
import { type Answer, deciding } from "./access";

const answer = (allowed: boolean, holds: boolean[]): Answer => ({
  action: "read",
  allowed,
  steps: [
    { kind: "guard", rule: "a member", holds: holds[0] },
    { kind: "allow", rule: "the owner", holds: holds[1] },
    { kind: "deny", rule: "archived", holds: holds[2] },
  ],
});

it("names the step that decides", () => {
  expect(deciding(answer(true, [true, true, false]))).toContain("the owner");
  expect(deciding(answer(false, [false, true, false]))).toContain("a member");
  expect(deciding(answer(false, [true, true, true]))).toContain("archived");
  expect(deciding(answer(false, [true, false, false]))).toMatch(/^No rule/);
});

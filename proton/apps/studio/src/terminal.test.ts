import { expect, it, vi } from "vitest";

vi.mock("@xterm/xterm", () => ({}));
vi.mock("@xterm/addon-fit", () => ({}));

import { atWork, bareTitle } from "./terminal";

it("tells an agent at work by its window's name", () => {
  for (const title of ["◐ Claude Code", "⠋ app"]) {
    expect(atWork(title)).toBe(true);
  }
  for (const title of ["✳ Claude Code", "app", ""]) {
    expect(atWork(title)).toBe(false);
  }
  expect(bareTitle("✳ Žurka")).toBe("Žurka");
});

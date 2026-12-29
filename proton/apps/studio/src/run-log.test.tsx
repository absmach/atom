import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import * as React from "react";
import { afterEach, describe, expect, it } from "vitest";
import { type Kept, LOOK, Log, only, read, take } from "./run-log";

const LINES = [
  '2026-12-22T01:45:59.815107Z  INFO atom: starting atom version="1.0.0"',
  "2026-12-22T01:45:59.894103Z  WARN atom_domain::authz::contract: the app does not declare Platform:create_tenant",
  "2026-12-22T01:46:00.100000Z ERROR atom::runtime: the database is gone",
  "  VITE v7.3.8  ready in 105 ms",
  "npm error code ENOENT",
];

function Shown({ kept }: { kept: Kept }) {
  const [look, setLook] = React.useState(LOOK);
  const change = (to: Partial<typeof LOOK>) => setLook({ ...look, ...to });
  return <Log kept={kept} look={look} onLook={change} />;
}

describe("the run's log", () => {
  afterEach(cleanup);

  it("reads Atom's traced lines and the others", () => {
    const [info, warn, error, vite, npm] = LINES.map(read);
    expect(info).toMatchObject({
      level: "info",
      target: "atom",
      message: 'starting atom version="1.0.0"',
    });
    expect(info.time).toMatch(/\d\d:\d\d:\d\d/);
    expect(warn).toMatchObject({
      level: "warn",
      target: "atom_domain::authz::contract",
    });
    expect(error.level).toBe("error");
    expect(vite).toMatchObject({
      level: "info",
      time: null,
      target: null,
      message: LINES[3],
    });
    expect(npm.level).toBe("error");
  });

  it("shows only the lines asked for", () => {
    const all = LINES.map(read);
    expect(only(all, "all", "")).toHaveLength(5);
    expect(only(all, "warn", "").map((l) => l.level)).toEqual([
      "warn",
      "error",
      "error",
    ]);
    expect(only(all, "error", "")).toHaveLength(2);
    expect(only(all, "all", "VITE")).toEqual([all[3]]);
    expect(only(all, "warn", "platform")).toEqual([all[1]]);
  });

  const kept = (texts: string[], first = 0) =>
    take(undefined, { first, at: first, lines: texts });

  it("says what it holds, and finds a line", async () => {
    render(<Shown kept={kept(LINES)} />);
    screen.getByText("5 lines · 2 errors · 1 warning");
    expect(screen.getByRole("log").textContent).toContain(
      "the database is gone",
    );
    await userEvent.type(
      screen.getByLabelText("Find in the log"),
      "nothing like it",
    );
    expect(screen.getByRole("log").textContent).toBe(
      "No line here is like that.",
    );
  });

  it("takes in only what is new, and lets go of what Studio did", () => {
    let log = kept(["a", "b", "c"]);
    log = take(log, { first: 1, at: 3, lines: ["d"] });
    expect(log.first).toBe(1);
    expect(log.lines.map((l) => l.text)).toEqual(["b", "c", "d"]);
    // Another run, or another Studio: none of the old lines.
    log = take(log, { first: 4, at: 4, lines: ["e"] });
    expect(log.lines.map((l) => l.text)).toEqual(["e"]);
    log = take(log, { first: 0, at: 0, lines: ["x"] });
    expect([log.first, log.lines.length]).toEqual([0, 1]);
  });

  it("shows every line once while the first ones go", () => {
    const texts = Array.from({ length: 250 }, (_, i) => `line ${i};`);
    const { rerender } = render(<Shown kept={kept(texts, 30)} />);
    const shown = () => screen.getByRole("log").textContent;
    expect(shown()).toBe(texts.join(""));
    const later = [...texts.slice(7), "last;"];
    rerender(<Shown kept={kept(later, 37)} />);
    expect(shown()).toBe(later.join(""));
  });

  it("draws the last lines of a long log, finds any, and shows more", async () => {
    const texts = Array.from({ length: 3000 }, (_, i) => `line ${i};`);
    render(<Shown kept={kept(texts)} />);
    const log = screen.getByRole("log");
    expect(log.textContent).toContain("line 2999;");
    expect(log.textContent).not.toContain("line 1999;");
    await userEvent.click(
      screen.getByRole("button", { name: "Show earlier lines · 2000" }),
    );
    expect(log.textContent).toContain("line 1000;");
    await userEvent.type(screen.getByLabelText("Find in the log"), "line 7;");
    expect(log.textContent).toBe("line 7;");
  });
});

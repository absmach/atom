import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { Log, only, read } from "./run-log";

const LINES = [
  '2026-12-22T01:45:59.815107Z  INFO atom: starting atom version="1.0.0"',
  "2026-12-22T01:45:59.894103Z  WARN atom_domain::authz::contract: the app does not declare Platform:create_tenant",
  "2026-12-22T01:46:00.100000Z ERROR atom::runtime: the database is gone",
  "  VITE v7.3.8  ready in 105 ms",
  "npm error code ENOENT",
];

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

  it("opens by itself when it matters, and says what it holds when closed", async () => {
    const { rerender } = render(<Log lines={LINES} open={false} />);
    const toggle = screen.getByRole("button", { name: /^Log/ });
    expect(toggle.textContent).toContain("5 lines · 2 errors · 1 warning");
    expect(screen.queryByRole("log")).toBeNull();
    rerender(<Log lines={LINES} open />);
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
    // Closed by a person, it stays closed while it still matters.
    await userEvent.click(toggle);
    rerender(<Log lines={[...LINES, "more"]} open />);
    expect(screen.queryByRole("log")).toBeNull();
  });
});

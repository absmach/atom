// The bar at the foot of the board.

import { afterEach, expect, it, vi } from "vitest";
import { AtomCanvasBar } from "./bar";
import type { AtomCanvas } from "./board";
import type { Editor } from "./editor";

afterEach(() => {
  document.body.innerHTML = "";
});

const drawn = () => new Promise((r) => setTimeout(r));

async function bar() {
  const done: string[] = [];
  const editor = Object.assign(new EventTarget(), {
    state: { element: { ref: 1 }, also: [], undoable: 1, redoable: 0 },
    undo: () => done.push("undo"),
    copy: () => done.push("copy"),
  }) as unknown as Editor;
  const board = Object.assign(document.createElement("div"), {
    zoomLevel: 0.38,
    selected: "home",
    locked: null as string | null,
    fit: (key?: string) => done.push(`fit ${key ?? "all"}`),
  });
  const el = new AtomCanvasBar();
  document.body.append(el);
  el.connect(editor, board as unknown as AtomCanvas);
  await drawn();
  const buttons = () => [...(el.shadowRoot?.querySelectorAll("button") ?? [])];
  const named = (name: string) => {
    const b = buttons().find(
      (b) => (b.getAttribute("aria-label") ?? b.textContent) === name,
    );
    if (!b) throw new Error(`no ${name}`);
    return b;
  };
  return { el, board, done, buttons, named };
}

it("does what is done with the board as a whole", async () => {
  const { el, done, named } = await bar();
  expect(el.shadowRoot?.querySelector("output")?.textContent).toBe("38%");
  for (const name of ["Undo", "Copy", "Fit", "This screen"])
    named(name).click();
  expect(done).toEqual(["undo", "copy", "fit all", "fit home"]);
  expect(named("Redo").disabled).toBe(true);
  // A host that knows of more steps says so.
  el.steps = { undo: false, redo: true };
  await drawn();
  expect([named("Undo").disabled, named("Redo").disabled]).toEqual([
    true,
    false,
  ]);
});

it("turns the grid and free moves on and off, and remembers them", async () => {
  const kept = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => kept.get(k) ?? null,
    setItem: (k: string, v: string) => kept.set(k, v),
  });
  const { board, named } = await bar();
  const grid = board as unknown as { grid: boolean };
  expect(grid.grid).toBe(true);
  named("Grid").click();
  expect(grid.grid).toBe(false);
  expect(board).toMatchObject({ free: false });
  named("Free move").click();
  expect((await bar()).board).toMatchObject({ grid: false, free: true });
  vi.unstubAllGlobals();
});

it("has the same buttons as its screens are played, and asks for a mode", async () => {
  const { el, buttons, named } = await bar();
  const asked: string[] = [];
  el.addEventListener("mode", (e) =>
    asked.push((e as CustomEvent<{ mode: string }>).detail.mode),
  );
  const before = buttons().length;
  named("Play").click();
  expect(asked).toEqual(["use"]);
  // It is the host who sets it.
  expect(named("Edit").getAttribute("aria-pressed")).toBe("true");
  el.mode = "use";
  await drawn();
  expect(buttons()).toHaveLength(before);
  expect(
    buttons()
      .filter((b) => !b.disabled)
      .map((b) => b.textContent),
  ).toEqual(["Edit", "Play"]);
});

it("changes nothing on a locked board, and still moves it", async () => {
  const { board, named } = await bar();
  board.locked = "blur";
  board.dispatchEvent(new Event("locked"));
  await drawn();
  expect(named("Undo").disabled && named("Copy").disabled).toBe(true);
  expect(named("Zoom in").disabled || named("Fit").disabled).toBe(false);
});

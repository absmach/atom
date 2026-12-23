// What the panel offers of the theme's colours.

import { afterEach, expect, it } from "vitest";
import type { Editor } from "./editor";
import { AtomCanvasInspector } from "./inspector";

afterEach(() => {
  for (const e of document.querySelectorAll("atom-canvas-inspector"))
    e.remove();
});

async function fills(colours: Record<string, string>, now: string) {
  const editor = Object.assign(new EventTarget(), {
    state: {
      element: {
        ref: 1,
        name: "h1",
        marks: [],
        layers: [{ name: "h1", depth: 0, current: true }],
        look: { backgroundColor: now },
      },
      also: [],
      colours,
      can: {},
    },
  }) as unknown as Editor;
  const panel = new AtomCanvasInspector();
  document.body.append(panel);
  panel.connect(editor);
  await Promise.resolve();
  const group = panel.shadowRoot?.querySelector('[aria-label="Fill"]');
  return [...(group?.querySelectorAll("button") ?? [])].map((b) => ({
    name: b.title,
    on: b.getAttribute("aria-pressed") === "true",
  }));
}

it("offers colours that look the same once", async () => {
  const theme = { "--paper": "#ffffff", "--card": "#fff", "--ink": "#111111" };
  expect(await fills(theme, "rgb(255, 255, 255)")).toEqual([
    { name: "paper", on: true },
    { name: "ink", on: false },
  ]);
});

it("offers two rows of colours, the one it has among them", async () => {
  const theme = Object.fromEntries(
    Array.from({ length: 20 }, (_, i) => [`--c${i}`, `rgb(${i}, 0, 0)`]),
  );
  const shown = await fills(theme, "rgb(18, 0, 0)");
  expect(shown).toHaveLength(13);
  expect(shown.filter((c) => c.on)).toEqual([{ name: "c18", on: true }]);
});

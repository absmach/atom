// What the panel offers of an element, and a host's own tabs in it.

import { afterEach, expect, it, vi } from "vitest";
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

async function panelOf(look: Record<string, string>) {
  const editor = Object.assign(new EventTarget(), {
    look: vi.fn(),
    state: {
      element: {
        ref: 1,
        name: "h1",
        marks: [],
        layers: [{ name: "h1", depth: 0, current: true }],
        look,
      },
      also: [],
      colours: {},
      can: {},
    },
  });
  const panel = new AtomCanvasInspector();
  document.body.append(panel);
  panel.connect(editor as unknown as Editor);
  await Promise.resolve();
  const field = (name: string) =>
    panel.shadowRoot?.querySelector(
      `[aria-label="${name}"]`,
    ) as HTMLInputElement;
  return { panel, field };
}

it("shows a host's own tab, and keeps what is in it", async () => {
  const { panel, field } = await panelOf({});
  const mine = document.createElement("div");
  mine.slot = "mine";
  panel.append(mine);
  panel.without = ["margin"];
  panel.tabs = [["mine", "Mine"]];
  const heard = vi.fn();
  panel.addEventListener("tab", (e) => heard((e as CustomEvent).detail.tab));
  await Promise.resolve();
  expect(field("Margin in pixels")).toBeNull();
  expect(field("Padding in pixels")).not.toBeNull();
  const tab = [
    ...(panel.shadowRoot?.querySelectorAll<HTMLElement>('[role="tab"]') ?? []),
  ];
  tab[2].click();
  await Promise.resolve();
  expect(heard).toHaveBeenCalledWith("mine");
  expect(mine.assignedSlot?.hidden).toBe(false);
  expect(field("Padding in pixels")).toBeNull();
});

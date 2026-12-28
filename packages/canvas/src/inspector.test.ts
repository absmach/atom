// What the panel offers of an element, and a host's own tabs in it.

import { afterEach, expect, it, vi } from "vitest";
import type { Editor } from "./editor";
import { AtomCanvasInspector, byPointer } from "./inspector";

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
  const enter = (name: string, value: string) => {
    field(name).value = value;
    field(name).dispatchEvent(new Event("change"));
    return editor.look.mock.lastCall?.[0];
  };
  return { editor, panel, field, enter };
}

it("has what is typed next replace a number, also once drawn again", async () => {
  const { editor, field } = await panelOf({ borderRadius: "0px" });
  field("Corners in pixels").select();
  field("Corners in pixels").focus();
  const select = vi.spyOn(HTMLInputElement.prototype, "select");
  const again = async () => {
    const was = field("Corners in pixels");
    editor.dispatchEvent(new Event("change"));
    await Promise.resolve();
    expect(field("Corners in pixels")).not.toBe(was);
  };
  await again();
  expect(select).toHaveBeenCalledTimes(1);
  // Not what is being typed.
  field("Corners in pixels").value = "1";
  await again();
  expect(field("Corners in pixels").value).toBe("1");
  expect(select).toHaveBeenCalledTimes(1);
  select.mockRestore();
});

it("moves along one axis and keeps the other", async () => {
  const { field, enter } = await panelOf({ translate: "12px -4px" });
  expect(field("Move Y in pixels").value).toBe("-4");
  expect(enter("Move X in pixels", "20")).toEqual({ translate: "20px -4px" });
  expect(enter("Move Y in pixels", "")).toEqual({ translate: "12px 0px" });
});

it("is not moved once it is back where it was", async () => {
  const { enter } = await panelOf({ translate: "12px" });
  expect(enter("Move X in pixels", "0")).toEqual({ translate: null });
});

it("shows a choice that it does not offer, and takes one away", async () => {
  const { field, enter } = await panelOf({ fontWeight: "550" });
  expect(field("Weight").value).toBe("550");
  expect(enter("Weight", "700")).toEqual({ fontWeight: "700" });
  expect(enter("Weight", "")).toEqual({ fontWeight: null });
});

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

it("opens the small menu at the pointer, off the handles of what is picked", () => {
  const menu = { width: 200, height: 38 };
  const room = { width: 1000, height: 700 };
  const at = (x: number, y: number, on: Parameters<typeof byPointer>[3]) => {
    const p = byPointer({ x, y }, menu, room, on);
    return [p.x, p.y];
  };
  const tall = { x: 100, y: 100, width: 600, height: 400 };
  expect(at(200, 200, null)).toEqual([208, 208]);
  expect(at(200, 200, tall)).toEqual([208, 208]);
  // Its lower edge is close: over the pointer.
  expect(at(300, 480, tall)).toEqual([308, 434]);
  // So is the handle at the middle of its right edge.
  expect(at(690, 290, tall)).toEqual([698, 244]);
  // A row has handles above and below: past the nearer edge.
  const row = { x: 100, y: 300, width: 240, height: 30 };
  expect(at(165, 317, row)).toEqual([149, 336.5]);
  expect(at(165, 310, row)).toEqual([149, 255.5]);
  // A thin one has only the last corner's.
  expect(at(165, 312, { ...row, width: 500, height: 24 })).toEqual([173, 320]);
  // At the end of the room it is moved into it, and never under the pointer.
  expect(at(990, 690, null)).toEqual([792, 644]);
  expect(at(300, 660, null)).toEqual([308, 614]);
});

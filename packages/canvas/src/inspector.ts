/**
 * `<atom-canvas-toolbar>`, which floats by the picked element, and
 * `<atom-canvas-inspector>`, the panel beside the board: what the element is,
 * how it looks, what can be done to it and why not. Plain DOM over an
 * `Editor`, so that any host can use them. What they show of the app is
 * written as text, never as markup.
 */

import type { AtomCanvas, Element as Picked, Rect } from "./board";
import { toHex } from "./colour";
import type { Editor, State } from "./editor";
import { type Choice, GROUPS, type Group } from "./looks";
import { PIECES } from "./source";

export type Child = Node | string | null | undefined | false;
type Props = Record<string, unknown>;

/** An element: `on…` listens, the rest are attributes. */
export function h(
  tag: string,
  props: Props = {},
  ...children: Child[]
): HTMLElement {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (v == null || v === false) continue;
    if (typeof v === "function")
      el.addEventListener(k.slice(2), v as EventListener);
    else el.setAttribute(k, v === true ? "" : String(v));
  }
  el.append(...children.filter((c): c is Node | string => !!c));
  return el;
}

const STYLE = `
:host { font: 13px/1.4 system-ui, sans-serif; color: var(--canvas-foreground, #1d1d1b); }
* { box-sizing: border-box; }
button, input, textarea, select { font: inherit; color: inherit; }
button { border: 1px solid var(--canvas-line, #e4e4df); background: transparent; border-radius: 6px; min-height: 26px; padding: 2px 8px; cursor: pointer; }
button:hover:not(:disabled) { background: var(--canvas-hover, #0000000d); }
button:disabled { opacity: .45; cursor: default; }
button[aria-pressed="true"], button[aria-expanded="true"] { border-color: var(--canvas-accent, #6d5dfc); box-shadow: 0 0 0 1px var(--canvas-accent, #6d5dfc); }
button.main { background: var(--canvas-accent, #6d5dfc); border-color: transparent; color: #fff; }
:is(button, input, textarea, select, summary):focus-visible { outline: 2px solid var(--canvas-accent, #6d5dfc); outline-offset: 1px; }
input, textarea, select { border: 1px solid var(--canvas-line, #e4e4df); border-radius: 6px; background: var(--canvas-card, #fff); padding: 4px 8px; min-width: 0; width: 100%; }
textarea { min-height: 56px; resize: vertical; }
.row { display: flex; flex-wrap: wrap; gap: 4px; align-items: center; }
.swatch { width: 26px; min-height: 26px; padding: 0; border-radius: 6px; border: 1px solid var(--canvas-line, #e4e4df); display: grid; place-items: center; }
.swatch i { width: 14px; height: 14px; border-radius: 4px; border: 1px solid var(--canvas-line, #e4e4df); }
.any { position: relative; }
.any i { border: 0; background: conic-gradient(#f43f5e, #f59e0b, #84cc16, #06b6d4, #6366f1, #d946ef, #f43f5e); }
.any input { position: absolute; inset: 0; width: 100%; height: 100%; padding: 0; border: 0; opacity: 0; cursor: pointer; }
.any:hover { background: var(--canvas-hover, #0000000d); }
.any[data-on] { border-color: var(--canvas-accent, #6d5dfc); box-shadow: 0 0 0 1px var(--canvas-accent, #6d5dfc); }
.any:focus-within { outline: 2px solid var(--canvas-accent, #6d5dfc); outline-offset: 1px; }
.any:has(:disabled) { opacity: .45; }
.muted { color: var(--canvas-muted, #6b6b66); }
.small { font-size: 12px; }
.refused { display: grid; gap: 6px; padding: 8px 10px; border-radius: 8px; border: 1px solid var(--canvas-alert, #c22f2f); }
.refused p { margin: 0; }
`;

/** The component whose JSX it is written in, when the page knows. */
const within = (s: State) => s.element?.marks[0]?.by;

let probe: HTMLElement | null = null;
/** A colour as the browser says it, to compare one with another. */
function plain(colour: string): string {
  if (!probe) {
    probe = h("span", { hidden: true });
    document.body.append(probe);
  }
  probe.style.color = "";
  probe.style.color = colour;
  return getComputedStyle(probe).color;
}

/** Any other colour, by the browser's own picker: shown as it is chosen, and
 * written once it is. `hold` keeps the field from being drawn anew meanwhile,
 * which would close the picker. */
function anyColour(
  editor: Editor,
  group: Group,
  { now, on, no, hold }: { now: string; on: boolean; no: boolean; hold: Hold },
): HTMLElement {
  let trying = false;
  const field = h("input", {
    type: "color",
    value: toHex(now) ?? "#ffffff",
    title: "Another colour",
    "aria-label": `${group.label} another colour`,
    "data-key": `${group.key} any`,
    disabled: no,
    onclick: () => hold(true),
    oninput: () => {
      hold(true);
      trying = true;
      editor.tryLook({ [group.key]: field.value });
    },
    onchange: () => {
      trying = false;
      hold(false);
      editor.look({ [group.key]: field.value });
    },
    onblur: () => {
      // The window lost the keyboard to the picker, not the field.
      if ((field.getRootNode() as ShadowRoot).activeElement === field) return;
      if (trying) editor.tryLook(null);
      trying = false;
      hold(false);
    },
  }) as HTMLInputElement;
  return h("span", { class: "swatch any", "data-on": on }, h("i"), field);
}

type Hold = (on: boolean) => void;

/** With the field for any other, two rows of the panel. */
const SWATCHES = 13;

/** The theme's colours to choose from: one of those that look the same, and
 * the one it has now among them. */
function swatches(colours: Record<string, string>, seen: string | null) {
  const all = new Map<string, { variable: string; value: string }>();
  for (const [variable, value] of Object.entries(colours)) {
    const as = plain(value);
    if (!all.has(as)) all.set(as, { variable, value });
  }
  const shown = [...all].map(([as, c]) => ({ ...c, on: as === seen }));
  const at = shown.findIndex((c) => c.on);
  if (at >= SWATCHES) shown.splice(SWATCHES - 1, 0, ...shown.splice(at, 1));
  return shown.slice(0, SWATCHES);
}

/** The choices of a part of the look, with the one it has now. */
function choices(editor: Editor, group: Group, hold: Hold): HTMLElement {
  const { element, colours, can } = editor.state;
  const now = element?.look[group.key] ?? "";
  const no = can?.look;
  const button = (c: Choice, on: boolean, content: Child, name?: string) =>
    h(
      "button",
      {
        type: "button",
        class: name ? "swatch" : null,
        title: name ?? c.value,
        "aria-label": `${group.label} ${name ?? c.label}`,
        "aria-pressed": String(on),
        "data-key": `${group.key} ${c.value}`,
        disabled: !!no,
        onclick: () => editor.look({ [group.key]: c.value }),
      },
      content,
    );
  const row = h("div", {
    class: "row",
    role: "group",
    "aria-label": group.label,
  });
  if (group.colour) {
    let known = !toHex(now);
    for (const { variable, value, on } of swatches(
      colours,
      now ? plain(now) : null,
    )) {
      known ||= on;
      const mark = h("i");
      mark.style.background = value;
      row.append(
        button(
          { label: variable, value: `var(${variable})` },
          on,
          mark,
          variable.replace(/^--(color-)?/, ""),
        ),
      );
    }
    if (!row.childElementCount)
      row.append(
        h("span", { class: "muted small" }, "The theme has no colours"),
      );
    row.append(anyColour(editor, group, { now, on: !known, no: !!no, hold }));
  }
  for (const c of group.choices ?? [])
    row.append(button(c, c.value === now, c.label));
  if (group.pixels) {
    const field = pixels(editor, group);
    field.style.width = "72px";
    row.append(field);
  }
  return row;
}

/** A number of pixels of its look; taken away once it is empty. */
function pixels(editor: Editor, group: Group): HTMLInputElement {
  const now = editor.state.element?.look[group.key] ?? "";
  return h("input", {
    type: "number",
    min: group.key === "margin" ? null : 0,
    "aria-label": `${group.label} in pixels`,
    placeholder: now || "–",
    value: /^-?[\d.]+px$/.test(now) ? Math.round(Number.parseFloat(now)) : "",
    "data-key": `${group.key} n`,
    disabled: !!editor.state.can?.look,
    onchange: (e: Event) => {
      const v = (e.target as HTMLInputElement).value;
      editor.look({ [group.key]: v === "" ? null : `${v}px` });
    },
  }) as HTMLInputElement;
}

/** One of a few, with what it has now first where that is none of them. */
function oneOf(editor: Editor, group: Group): HTMLElement {
  // Where nothing says how it is aligned, a page says "start".
  const now = (editor.state.element?.look[group.key] ?? "").replace(
    /^start$/,
    "left",
  );
  const offered = group.choices ?? [];
  const known = offered.some((c) => c.value === now);
  return h(
    "select",
    {
      "aria-label": group.label,
      "data-key": group.key,
      disabled: !!editor.state.can?.look,
      onchange: (e: Event) =>
        editor.look({
          [group.key]: (e.target as HTMLSelectElement).value || null,
        }),
    },
    !known && h("option", { value: now, selected: true }, now || "–"),
    ...offered.map((c) =>
      h("option", { value: c.value, selected: c.value === now }, c.label),
    ),
    h("option", { value: "" }, "Reset"),
  );
}

/** How far it is moved from where it would be, across or down. */
function moved(editor: Editor, axis: 0 | 1): HTMLElement {
  const now = editor.state.element?.look.translate ?? "";
  const parts = now && now !== "none" ? now.split(" ") : [];
  const at = [parts[0] ?? "0px", parts[1] ?? "0px"];
  const n = /^-?[\d.]+px$/.test(at[axis]) ? Number.parseFloat(at[axis]) : 0;
  return h("input", {
    type: "number",
    "aria-label": `Move ${"XY"[axis]} in pixels`,
    placeholder: at[axis] === "0px" ? "0" : at[axis],
    value: Math.round(n) || "",
    "data-key": `move ${axis}`,
    disabled: !!editor.state.can?.look,
    onchange: (e: Event) => {
      at[axis] = `${(e.target as HTMLInputElement).value || 0}px`;
      const none = at.every((v) => v === "0px");
      editor.look({ translate: none ? null : at.join(" ") });
    },
  });
}

/** Why the last change was not made, and to ask an agent for it. */
function refusal(editor: Editor): HTMLElement | null {
  const { refused } = editor.state;
  if (!refused) return null;
  return h(
    "div",
    { class: "refused", role: "alert" },
    h("p", {}, `Not changed: ${refused.why}.`),
    refused.wish &&
      editor.asks &&
      h(
        "div",
        { class: "row" },
        h(
          "button",
          {
            type: "button",
            class: "main",
            "data-key": "ask refused",
            onclick: () => editor.ask(),
          },
          "Ask the agent",
        ),
      ),
  );
}

/** Draws itself again as the editor changes, and keeps what is typed in it. */
export abstract class Drawn extends HTMLElement {
  protected editor: Editor | null = null;
  protected body = h("div", { class: "body" });
  #off: AbortController | null = null;
  #ref = -1;
  #queued = false;
  /** Drawn again only once let go of; whether it was to be meanwhile. */
  #held = false;
  #missed = false;
  protected hold = (on: boolean) => {
    this.#held = on;
    if (on || !this.#missed) return;
    this.#missed = false;
    this.draw();
  };

  constructor(style: string) {
    super();
    const root = this.attachShadow({ mode: "open" });
    const sheet = h("style");
    sheet.textContent = STYLE + style;
    root.append(sheet, this.body);
  }

  connect(editor: Editor, ..._: unknown[]) {
    this.disconnect();
    this.editor = editor;
    this.#off = new AbortController();
    editor.addEventListener("change", () => this.draw(), {
      signal: this.#off.signal,
    });
    // As on the board, but in a field, where it is what was typed.
    this.addEventListener(
      "keydown",
      (e) => {
        const at = e.composedPath()[0] as HTMLElement;
        if (!(e.ctrlKey || e.metaKey) || at.closest("input, textarea")) return;
        const key = e.key.toLowerCase();
        if (key !== "z" && key !== "y") return;
        e.preventDefault();
        if (key === "y" || e.shiftKey) editor.redo();
        else editor.undo();
      },
      { signal: this.#off.signal },
    );
    this.draw();
    return this.#off.signal;
  }

  disconnect() {
    this.#held = this.#missed = false;
    this.#off?.abort();
    this.#off = null;
    this.editor = null;
  }

  disconnectedCallback() {
    this.disconnect();
  }

  /** Once for all that changes at a time. */
  draw() {
    if (this.#queued) return;
    this.#queued = true;
    queueMicrotask(() => {
      this.#queued = false;
      // Another element is picked: what was held is not of it.
      if (this.#held && this.editor?.state.element?.ref === this.#ref)
        this.#missed = true;
      else if (this.editor) {
        this.#held = this.#missed = false;
        this.#again(this.editor);
      }
    });
  }

  #again(editor: Editor) {
    const root = this.shadowRoot as ShadowRoot;
    const ref = editor.state.element?.ref ?? -1;
    const at = root.activeElement as HTMLInputElement | null;
    const key = at?.dataset.key;
    const { selectionStart: from, selectionEnd: to } = at ?? {};
    const same = ref === this.#ref;
    this.#ref = ref;
    const open = new Set(
      [...root.querySelectorAll<HTMLElement>("details[open]")].map(
        (d) => d.dataset.key,
      ),
    );
    const typed = new Map<string | undefined, string>();
    if (same)
      for (const i of root.querySelectorAll<HTMLInputElement>(
        "input, textarea",
      ))
        if (
          i.value !== i.defaultValue &&
          (i === at || i.localName === "textarea")
        )
          typed.set(i.dataset.key, i.value);
    this.body.replaceChildren(
      ...this.view(editor).filter((c): c is Node => !!c),
    );
    for (const d of root.querySelectorAll<HTMLElement>("details"))
      if (open.has(d.dataset.key)) d.setAttribute("open", "");
    for (const i of root.querySelectorAll<HTMLInputElement>(
      "input, textarea",
    )) {
      const v = typed.get(i.dataset.key);
      if (v !== undefined) i.value = v;
    }
    if (!key) return;
    const back = [
      ...root.querySelectorAll<HTMLInputElement>("[data-key]"),
    ].find((e) => e.dataset.key === key);
    back?.focus({ preventScroll: true });
    // What is typed next goes where it would have gone. A number does not say
    // what is selected in it: one just come to is, and typing replaces it.
    if (from != null && to != null) back?.setSelectionRange?.(from, to);
    else if (!typed.has(key)) back?.select?.();
  }

  protected abstract view(editor: Editor): Child[];
}

const BAR = `
:host([hidden]) { display: none; }
:host { font-size: 14px; position: absolute; inset: 0; pointer-events: none; overflow: clip; container-type: inline-size; }
/* In one place whatever is picked, and however the board is moved: what
   belongs to it stands on it. */
.body { position: absolute; inset: 0; padding: 0 8px 12px; display: flex; flex-direction: column-reverse; align-items: center; gap: 8px; }
.body > *, .away { pointer-events: auto; max-width: 100%; background: var(--canvas-card, #fff); border: 1px solid var(--canvas-line, #e4e4df); border-radius: 14px; box-shadow: 0 1px 2px #0000001a, 0 8px 28px #0000002e; }
.body > .refused { border-color: var(--canvas-alert, #c22f2f); }
.bar { display: flex; flex-wrap: wrap; justify-content: center; gap: 2px; padding: 5px; }
.bar button { display: grid; justify-items: center; align-content: center; gap: 3px; min-width: 50px; min-height: 46px; padding: 4px 6px; border: 0; border-radius: 9px; font-size: 11px; line-height: 14px; transition: background .12s, color .12s; }
.bar button:not(.ask) > span { color: var(--canvas-muted, #6b6b66); }
.bar button:hover:not(:disabled) > span { color: inherit; }
.bar button[aria-expanded="true"] { box-shadow: none; background: var(--tint); color: var(--canvas-accent, #6d5dfc); }
.bar button[aria-expanded="true"] > span { color: inherit; }
.bar button[data-key="remove"]:hover:not(:disabled) { color: var(--canvas-alert, #c22f2f); }
.bar hr { width: 1px; margin: 8px 3px; border: 0; background: var(--canvas-line, #e4e4df); }
svg { width: 18px; height: 18px; fill: none; stroke: currentColor; stroke-width: 1.75; stroke-linecap: round; stroke-linejoin: round; }
/* The element's own colours, on what changes them. */
.paint { width: 18px; height: 18px; border-radius: 5px; box-shadow: inset 0 0 0 1px #8886; }
.paint.none { background: linear-gradient(to top right, transparent 46%, var(--canvas-alert, #c22f2f) 46% 54%, transparent 54%); }
.ink { filter: drop-shadow(0 0 .6px #999); width: 18px; height: 18px; border-bottom: 4px solid; font: 700 13px/13px system-ui, sans-serif; text-align: center; color: var(--canvas-foreground, #1d1d1b); }
.many { align-self: center; padding: 0 10px; font-weight: 600; }
.bar .ask { --canvas-hover: var(--tint); padding: 4px 10px; color: var(--canvas-accent, #6d5dfc); font-weight: 600; background: var(--tint); }
.bar .ask:hover { filter: brightness(1.08); }
.bar .ask, .bar button { --tint: color-mix(in srgb, var(--canvas-accent, #6d5dfc) 13%, transparent); }
::slotted([slot="agent"]) { display: block; width: 18px; height: 18px; flex: none; transition: rotate .3s, scale .3s; }
.ask:hover ::slotted([slot="agent"]) { rotate: 20deg; scale: 1.12; }
.pop { display: flex; flex-wrap: wrap; justify-content: center; gap: 4px; padding: 8px; }
.pop button { min-height: 32px; }
.add { display: grid; gap: 4px; }
.add span { width: 40px; padding-left: 4px; }
.pop .swatch { width: 32px; min-height: 32px; }
.pop .swatch i { width: 18px; height: 18px; }
/* By the pointer: the few things done most, and what they open. */
.body > .quick, .body > .by { position: absolute; left: 0; top: 0; }
.quick { display: flex; align-items: center; gap: 1px; padding: 3px; border-radius: 11px; }
.quick button { display: inline-flex; align-items: center; gap: 6px; min-height: 30px; padding: 4px 7px; border: 0; border-radius: 8px; }
.quick button[data-key="quick remove"]:hover:not(:disabled) { color: var(--canvas-alert, #c22f2f); }
.quick .ask { padding: 4px 10px; font-size: 13px; font-weight: 600; color: var(--canvas-accent, #6d5dfc); }
.quick .ask i { display: contents; }
.quick svg, .quick .ask i > * { display: block; width: 16px; height: 16px; }
.quick .ask i > * * { display: block; max-width: 100%; max-height: 100%; }
.quick .ask { white-space: nowrap; }
.away { position: absolute; top: 12px; left: 50%; translate: -50%; min-height: 0; max-width: min(320px, calc(100% - 16px)); padding: 5px 12px; border-radius: 99px; font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.away[hidden] { display: none; }
.away:hover:not(:disabled) { background: var(--canvas-card, #fff); color: var(--canvas-accent, #6d5dfc); }
.note { display: grid; gap: 8px; padding: 10px; width: 360px; }
.note .row { justify-content: flex-end; }
@container (max-width: 680px) {
  .bar button { min-width: 36px; min-height: 36px; padding: 4px; }
  .bar button > span, .bar slot[name="ask"] { display: none; }
}
@container (max-width: 500px) {
  .bar { gap: 0; }
  .bar hr { display: none; }
}
@media (prefers-reduced-motion: no-preference) {
  .new { animation: grow .18s cubic-bezier(.2, .9, .3, 1.2); transform-origin: 50% 100%; }
  .quick.new, .by.new { animation-name: open; transform-origin: 0 0; }
}
@keyframes grow { from { opacity: 0; transform: translateY(10px) scale(.94); } }
@keyframes open { from { opacity: 0; transform: scale(.9); } }
`;

/** What is on a button, in a box of 24. */
const GLYPHS: Record<string, string> = {
  type: "M4 7V4h16v3M12 4v16M9 20h6",
  textAlign: "M4 6h16M4 12h10M4 18h13",
  borderRadius: "M4 20v-8a8 8 0 0 1 8-8h8",
  padding: "M4 4h16v16H4zM9 9h6v6H9z",
  add: "M12 5v14M5 12h14",
  group: "M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4M9 9h6v6H9z",
  duplicate: "M9 9h11v11H9zM5 15H4V4h11v1",
  less: "M6 12h12",
  undo: "M9 14L4 9l5-5M4 9h10a6 6 0 0 1 0 12h-3",
  redo: "M15 14l5-5-5-5M20 9H10a6 6 0 0 0 0 12h3",
  paste: "M9 4h6v3H9zM9 5H6v15h12V5h-3",
  edit: "M5 4l14 6-6 2-2 6z",
  use: "M8 5l11 7-11 7z",
  move: "M12 4v16M4 12h16M9 7l3-3 3 3M9 17l3 3 3-3M7 9l-3 3 3 3M17 9l3 3-3 3",
  remove: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5",
};

export function glyph(key: string, look: Record<string, string> = {}): Element {
  if (key === "backgroundColor") {
    const now = look[key];
    const none = !now || toHex(now) === null || /, ?0\)$/.test(now);
    const mark = h("i", { class: none ? "paint none" : "paint" });
    if (!none) mark.style.backgroundColor = now;
    return mark;
  }
  if (key === "color") {
    const mark = h("i", { class: "ink" }, "A");
    mark.style.borderColor = look[key] ?? "";
    return mark;
  }
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(svg.namespaceURI, "path");
  path.setAttribute("d", GLYPHS[key] ?? "");
  svg.append(path);
  return svg;
}

const cap = (s: string) => s[0].toUpperCase() + s.slice(1);

/** By the element: the changes made most. */
const QUICK = [
  "backgroundColor",
  "color",
  "textAlign",
  "borderRadius",
  "padding",
];

/** A place on the canvas that was pressed, and what was opened there. */
interface Near {
  /** On the toolbar, as the board was then. */
  x: number;
  y: number;
  view: AtomCanvas["view"];
  /** How far the page has moved since, as when it is scrolled. */
  by: { x: number; y: number };
  /** Where the element was when last heard of. */
  from: Rect | null;
  /** The element, on the toolbar as it was then. */
  box?: Rect | null;
  ref?: number;
  /** When an element was clicked; 0 for a pin, which has no small menu. */
  when: number;
}

/** How far a handle, by which the picked element is sized, can be grabbed
 * from its middle; and up to which size an element has but the last. */
const GRAB = 6.5;
const SMALL = 27;

/** Where the small menu opens: right by the pointer, and not under it, for the
 * next click may be the second of two. Where that would cover a handle of
 * the element `on`, it is the nearest place that does not. */
export function byPointer(
  { x, y }: { x: number; y: number },
  { width: w, height: h }: { width: number; height: number },
  room: { width: number; height: number },
  on: Rect | null,
) {
  const into = (v: number, size: number, of: number) =>
    Math.max(8, Math.min(of - size - 8, v));
  const grips: [number, number][] = [];
  const edges: number[] = [];
  if (on) {
    const small = Math.min(on.width, on.height) < SMALL;
    for (const i of small ? [1] : [0, 0.5, 1])
      for (const j of small ? [1] : [0, 0.5, 1])
        if (i !== 0.5 || j !== 0.5)
          grips.push([on.x + on.width * i, on.y + on.height * j]);
    const [under, over] = [on.y + on.height + GRAB, on.y - GRAB - h];
    edges.push(under, over);
    if (y - (over + h) < under - y) edges.reverse();
  }
  const places = [
    { x: x + 8, y: y + 8 },
    { x: x + 8, y: y - 8 - h },
    ...edges.map((edge) => ({ x: x - 16, y: edge })),
  ].map((at) => ({ ...at, x: into(at.x, w, room.width) }));
  const fit = places.filter((at) => at.y >= 8 && at.y + h <= room.height - 8);
  const free = (at: { x: number; y: number }) =>
    !grips.some(
      ([px, py]) =>
        px > at.x - GRAB &&
        px < at.x + w + GRAB &&
        py > at.y - GRAB &&
        py < at.y + h + GRAB,
    );
  const at = fit.find(free) ?? fit[0] ?? places[0];
  return { x: at.x, y: into(at.y, h, room.height) };
}

/** A product puts its own mark on what asks its agent, as a child with
 * `slot="agent"`, and its own word for it with `slot="ask"`. */
export class AtomCanvasToolbar extends Drawn {
  #board: AtomCanvas | null = null;
  #rect: Rect | null = null;
  /** The element that `#rect` is of. */
  #at: Picked | null = null;
  /** Where the small menu is: where an element was clicked, until something
   * else is. Without one, all is on the bar. */
  #near: Near | null = null;
  /** A click may be the first of two. */
  #soon: ReturnType<typeof setTimeout> | undefined;
  /** A host's own field, and where it was opened, if not on the bar. */
  #held: { el: HTMLElement; near: Near | null } | null = null;
  #sizes: ResizeObserver | null = null;
  /** What was there as it was last drawn: only what is new to it moves. */
  #shown = new Set<string>();
  #away = h("button", {
    type: "button",
    hidden: true,
    class: "away",
    title: "Show the screen it is on",
    onclick: () => {
      const { tile } = this.editor?.state ?? {};
      if (tile) this.#board?.fit(tile);
    },
  });
  #open: string | null = null;
  #for = -1;
  /** What was written for the agent and not sent, by the element: a click
   * elsewhere loses none of it. */
  #drafts = new Map<string, string>();
  /** Whether the field is to take the keyboard as it is drawn. */
  #toType = false;
  /** The element whose note is being written. */
  #about = "";

  constructor() {
    super(BAR);
    // Apart from the menu, for nothing there to move as it comes and goes.
    this.shadowRoot?.append(this.#away);
  }

  override connect(editor: Editor, board: AtomCanvas) {
    this.#board = board;
    const signal = super.connect(editor);
    board.addEventListener(
      "box",
      (e) => {
        const d = (e as CustomEvent).detail;
        if (d.key !== editor.state.tile) return;
        this.#moved(d.rect);
        this.#place();
        this.#follow();
      },
      { signal },
    );
    board.addEventListener(
      "view",
      () => {
        this.#place();
        this.#follow();
      },
      { signal },
    );
    const near = (x: number, y: number, when: number): Near => ({
      ...{ x, y, when, view: board.view },
      ...{ by: { x: 0, y: 0 }, from: this.#rect },
    });
    board.addEventListener("press", () => this.#leave(), { signal });
    board.addEventListener(
      "pointerdown",
      (e) => {
        const on = e.composedPath()[0] as HTMLElement;
        if (!on.matches?.(".pin")) return;
        this.#leave();
        // What a pin opens, opens by it.
        const r = this.getBoundingClientRect();
        this.#near = near(e.clientX - r.x, e.clientY - r.y, 0);
      },
      { signal },
    );
    board.addEventListener(
      "tap",
      (e) => {
        const { x, y } = (e as CustomEvent).detail;
        clearTimeout(this.#soon);
        this.#soon = setTimeout(() => {
          this.#near = near(x, y, performance.now());
          this.draw();
        }, 120);
      },
      { signal },
    );
    // What moves with the board comes under a pointer that moves it.
    this.shadowRoot?.addEventListener("wheel", this.#wheel, { signal });
    const sizes = new ResizeObserver(() => this.#settle());
    sizes.observe(this);
    this.#sizes = sizes;
    signal.addEventListener("abort", () => {
      sizes.disconnect();
      clearTimeout(this.#soon);
      this.#near = this.#held = null;
    });
    editor.addEventListener("annotate", () => this.#annotate(true), { signal });
    this.shadowRoot?.addEventListener(
      "keydown",
      (e) => {
        if ((e as KeyboardEvent).key !== "Escape") return;
        this.#open = null;
        this.draw();
        board.focus({ preventScroll: true });
      },
      { signal },
    );
    return signal;
  }

  /** Have a host's own field stand where the toolbar's would: by the small
   * menu, or else on the bar. It is to be laid over the board as the toolbar
   * is, with `position: absolute`. Told again, it is put there again; none,
   * and it is let go of. A `leave` event asks the host to close it. */
  stand(el: HTMLElement | null) {
    const was = this.#held;
    if (was && was.el !== el) {
      this.#sizes?.unobserve(was.el);
      was.el.removeEventListener("wheel", this.#wheel);
    }
    if (!el) {
      this.#held = null;
      // A pin's place is only for what the pin opened.
      if (was && !this.#near?.when) this.#near = null;
      return;
    }
    if (was?.el !== el) {
      this.#sizes?.observe(el);
      el.addEventListener("wheel", this.#wheel, { passive: false });
      this.#renew();
    }
    this.#held = { el, near: this.#near ?? was?.near ?? null };
    this.#settle();
  }

  #wheel = (event: Event) => {
    const e = event as WheelEvent;
    // Long text, or a long thread, scrolls first.
    for (const el of e.composedPath()) {
      if (el instanceof HTMLElement && !e.ctrlKey) {
        const over = el.scrollHeight > el.clientHeight;
        if (over && /auto|scroll/.test(getComputedStyle(el).overflowY)) return;
      }
      if (el === e.currentTarget) break;
    }
    e.preventDefault();
    this.#board?.dispatchEvent(new WheelEvent("wheel", e));
  };

  /** Something else is pressed: what was opened closes. What was written is
   * kept for its element. */
  #leave() {
    clearTimeout(this.#soon);
    const held = this.#held;
    if (!this.#near && this.#open !== "note" && !held) return;
    this.stand(null);
    this.#near = null;
    if (this.#open === "note") this.#open = null;
    if (held) this.dispatchEvent(new Event("leave"));
    this.draw();
  }

  /** Where the element is now, and what was opened by it goes along. */
  #moved(rect: Rect | null, same = true) {
    this.#rect = rect;
    const near = this.#near ?? this.#held?.near;
    if (!near || !rect) return;
    if (near.from && same) {
      near.by.x += rect.x - near.from.x;
      near.by.y += rect.y - near.from.y;
    }
    near.from = rect;
  }

  /** Where the place that was pressed is now. */
  #now({ x, y, view, by }: Near) {
    const now = this.#board?.view ?? view;
    return {
      x: now.x + ((x - view.x) / view.zoom + by.x) * now.zoom,
      y: now.y + ((y - view.y) / view.zoom + by.y) * now.zoom,
    };
  }

  /** What opens now is to be seen: by the menu as that is, or on the bar when
   * the menu has left the view. */
  #renew() {
    const near = this.#near;
    if (!near || !this.#board) return;
    const { x, y } = this.#now(near);
    const seen =
      x >= 0 && y >= 0 && x <= this.clientWidth && y <= this.clientHeight;
    this.#near = seen
      ? {
          ...{ ...near, x, y, box: undefined },
          ...{ view: this.#board.view, by: { x: 0, y: 0 } },
        }
      : null;
  }

  /** What was opened on the canvas keeps its place there, at its own size. */
  #follow() {
    const near = this.#near ?? this.#held?.near;
    if (!near) return;
    const { x, y } = this.#now(near);
    const translate = `${x - near.x}px ${y - near.y}px`;
    for (const el of this.body.querySelectorAll<HTMLElement>(
      ":scope > .quick, :scope > .by",
    ))
      el.style.translate = translate;
    if (this.#held?.near) this.#held.el.style.translate = translate;
  }

  /** Put what is by the pointer there, in view and clear of the bar. */
  #settle() {
    const find = (name: string) =>
      this.body.querySelector<HTMLElement>(`:scope > .${name}`);
    const bar = find("bar")?.offsetHeight ?? 0;
    const { clientWidth: w, clientHeight: hh } = this;
    const low = hh - (bar && bar + 20);
    const into = (v: number, size: number, room: number) =>
      Math.max(8, Math.min(room - size - 8, v));
    const put = (el: HTMLElement, x: number, below: number, above: number) => {
      const { offsetWidth: mine, offsetHeight: tall } = el;
      const y = below + tall <= low - 8 ? below : above - tall;
      const at = { x: into(x, mine, w), y: into(y, tall, low), tall };
      Object.assign(el.style, { left: `${at.x}px`, top: `${at.y}px` });
      return at;
    };
    const quick = find("quick");
    const near = this.#near;
    let by = near && { x: near.x, y: near.y, tall: 0 };
    if (quick && near) {
      if (near.box === undefined) near.box = this.#where() || null;
      const { offsetWidth: width, offsetHeight: tall } = quick;
      const at = byPointer(
        near,
        { width, height: tall },
        { width: w, height: low },
        this.editor?.state.also.length ? null : near.box,
      );
      Object.assign(quick.style, { left: `${at.x}px`, top: `${at.y}px` });
      by = { ...at, tall };
    }
    const beside = (el: HTMLElement, at: { x: number; y: number }) => {
      const on = by ?? { ...at, tall: 0 };
      put(el, on.x, on.y + on.tall + 8, on.y - 8);
    };
    const note = find("by");
    if (note && near) beside(note, near);
    this.#follow();
    if (!this.#held) return;
    const { el, near: at } = this.#held;
    Object.assign(el.style, { bottom: "", maxHeight: "" });
    if (at) return beside(el, at);
    const bottom = bar ? bar + 20 : 12;
    Object.assign(el.style, {
      left: "50%",
      top: "auto",
      translate: "-50%",
      bottom: `${bottom}px`,
      maxHeight: `min(32rem, calc(100% - ${bottom + 8}px))`,
    });
  }

  /** Where the element is on the canvas. */
  #where() {
    const { tile, element } = this.editor?.state ?? {};
    return (
      tile && element && this.#rect && this.#board?.place(tile, this.#rect)
    );
  }

  /** It stays when the element leaves the view, so it says that this has. */
  #place() {
    const { element } = this.editor?.state ?? {};
    const at = this.#where();
    const seen =
      !at ||
      (at.x < this.clientWidth &&
        at.y < this.clientHeight &&
        at.x + at.width > 0 &&
        at.y + at.height > 0);
    this.#away.hidden = seen;
    this.#away.textContent = `Out of view: ${element?.words || element?.name}`;
  }

  /** Before the board is locked: a note that is half written goes among the
   * notes, for its element may be another afterwards. */
  async keep() {
    const wish = this.#drafts.get(this.#about)?.trim();
    if (this.#open !== "note" || !wish) return;
    this.#drafts.delete(this.#about);
    this.#annotate(false);
    await this.editor?.ask(wish, false);
  }

  #annotate(open: boolean) {
    this.#open = open ? "note" : null;
    this.#toType = open;
    if (open) this.#renew();
    this.draw();
  }

  /** What an agent should change, in words. */
  #note(editor: Editor, about: string): HTMLElement {
    const send = (now: boolean) => {
      const wish = text.value.trim();
      if (!wish) return text.focus();
      this.#drafts.delete(about);
      this.#annotate(false);
      editor.ask(wish, now);
      this.#board?.focus({ preventScroll: true });
    };
    const text = h("textarea", {
      "data-key": "note",
      "aria-label": "What should change here?",
      placeholder: "What should change here?",
      oninput: () => this.#drafts.set(about, text.value),
      onkeydown: (e: KeyboardEvent) => {
        if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
        e.preventDefault();
        send(true);
      },
    }) as HTMLTextAreaElement;
    text.value = this.#drafts.get(about) ?? "";
    return h(
      "div",
      { class: "note", role: "group", "aria-label": "For the agent" },
      text,
      h(
        "div",
        { class: "row" },
        h(
          "button",
          {
            type: "button",
            "data-key": "note later",
            title: "Keep it, to send with others",
            onclick: () => send(false),
          },
          "Add to notes",
        ),
        h(
          "button",
          {
            type: "button",
            class: "main",
            "data-key": "note now",
            title: "Enter; Shift+Enter for a new line",
            onclick: () => send(true),
          },
          "Ask the agent",
        ),
      ),
    );
  }

  protected view(editor: Editor) {
    const { element, tile, typing } = editor.state;
    const about = `${tile} ${element?.selector}`;
    if (element?.ref !== this.#for) {
      this.#for = element?.ref ?? -1;
      // Drawn anew by a change of the source, it is still the one written of.
      if (this.#open !== "note" || about !== this.#about) this.#open = null;
    }
    this.#about = about;
    if (element && element !== this.#at)
      this.#moved(element.rect, element.ref === this.#at?.ref);
    this.#at = element;
    const near = this.#near;
    if (near?.when && element) {
      near.ref ??= element.ref;
      // Another is picked, and not by the click: the pointer is elsewhere.
      if (near.ref !== element.ref) {
        if (performance.now() - near.when < 400)
          Object.assign(near, { ref: element.ref, box: undefined });
        else if (this.#open !== "note" && !this.#held?.near) this.#near = null;
      }
    }
    // Once it is drawn.
    queueMicrotask(() => {
      this.#place();
      this.#settle();
      if (!this.#toType) return;
      this.#toType = false;
      this.body.querySelector("textarea")?.focus({ preventScroll: true });
    });
    const parts = element && !typing ? this.#parts(editor, element, about) : [];
    const shown = new Set<string>();
    for (const [name, part] of parts) {
      if (!part) continue;
      shown.add(name);
      if (!this.#shown.has(name)) part.classList.add("new");
    }
    this.#shown = shown;
    return parts.map(([, part]) => part);
  }

  /** From the lower edge up, each with its name. */
  #parts(
    editor: Editor,
    element: Picked,
    about: string,
  ): [string, HTMLElement | null | undefined | false | ""][] {
    const { also, can } = editor.state;
    const face = (key: string, label: string) => [
      glyph(key, element.look),
      h("span", {}, label),
    ];
    const act = (
      key: string,
      label: string,
      title: string,
      no: string | null | undefined,
      run: () => void,
    ) =>
      h(
        "button",
        {
          type: "button",
          title: no ? `Not here: ${no}` : title,
          "aria-label": label,
          disabled: !!no,
          "data-key": key,
          onclick: run,
        },
        ...(GLYPHS[key] ? face(key, label) : [label]),
      );
    const open = (key: string, label: string, title: string, no?: Child) =>
      h(
        "button",
        {
          type: "button",
          "aria-label": label,
          "data-key": `open ${key}`,
          "aria-expanded": String(this.#open === key),
          disabled: !!no,
          title: no ? `Not here: ${no}` : title,
          onclick: () => {
            this.#open = this.#open === key ? null : key;
            this.draw();
          },
        },
        ...face(key, label),
      );
    const add = (where: "after" | "inside") =>
      !can?.[where] &&
      h(
        "div",
        { class: "row", role: "group", "aria-label": `Add ${where} it` },
        h("span", { class: "muted small" }, cap(where)),
        ...PIECES.map((p) =>
          act(`add ${where} ${p}`, cap(p), `A new ${p} ${where} it`, null, () =>
            editor.insert(p, where),
          ),
        ),
      );
    const looks = QUICK.flatMap((k) => GROUPS.find((g) => g.key === k) ?? []);
    const group = looks.find((g) => g.key === this.#open);
    const asks = (part: string, ...inside: Child[]) =>
      h(
        "button",
        {
          type: "button",
          class: "ask",
          "data-key": part,
          "aria-expanded": String(this.#open === "note"),
          title: "Tell the agent what to change here (A)",
          onclick: () => {
            const noted = this.#open === "note";
            this.#annotate(false);
            if (!noted) editor.annotate();
          },
        },
        ...inside,
      );
    const bar = () =>
      h(
        "div",
        {
          class: "bar",
          role: "toolbar",
          "aria-label": also.length
            ? `Change these ${also.length + 1}`
            : `Change the ${element.name}`,
        },
        also.length > 0 &&
          h("span", { class: "many" }, `${also.length + 1} picked`),
        element.words != null &&
          !also.length &&
          act(
            "type",
            "Edit text",
            "Type over it (Enter, or double-click)",
            can?.words,
            () => editor.type(),
          ),
        element.words != null && !also.length && h("hr"),
        ...looks.map((g) =>
          open(
            g.key,
            g.key === "color" ? "Colour" : g.label,
            g.label,
            can?.look,
          ),
        ),
        h("hr"),
        !also.length &&
          open("add", "Add", "Something new by it", can?.after && can.inside),
        !also.length &&
          act("group", "Group", "In a box of its own", can?.group, () =>
            editor.group(),
          ),
        act(
          "duplicate",
          "Duplicate",
          "A copy right after it",
          can?.duplicate,
          () => editor.duplicate(),
        ),
        act("remove", "Delete", "Take it away", can?.remove, () =>
          editor.remove(),
        ),
        editor.asks && h("hr"),
        editor.asks &&
          asks(
            "annotate",
            h("slot", { name: "agent" }),
            h("slot", { name: "ask" }, "Annotate"),
          ),
      );
    // A slot shows what it has once: here it is a copy.
    const own = (slot: string) => this.querySelector(`[slot="${slot}"]`);
    const mark = own("agent")?.cloneNode(true) as Element | undefined;
    mark?.removeAttribute("slot");
    const small = (
      key: string,
      label: string,
      no: string | null | undefined,
      run: () => void,
    ) =>
      h(
        "button",
        {
          type: "button",
          title: no ? `Not here: ${no}` : label,
          "aria-label": label,
          disabled: !!no,
          "data-key": `quick ${key}`,
          onclick: run,
        },
        glyph(key, element.look),
      );
    const quick = () =>
      h(
        "div",
        { class: "quick", role: "group", "aria-label": "At the pointer" },
        editor.asks &&
          asks(
            "quick annotate",
            mark && h("i", {}, mark),
            own("ask")?.textContent || "Annotate",
          ),
        element.words != null &&
          !also.length &&
          small("type", "Edit text", can?.words, () => editor.type()),
        small("duplicate", "Duplicate", can?.duplicate, () =>
          editor.duplicate(),
        ),
        small("remove", "Delete", can?.remove, () => editor.remove()),
      );
    const note = this.#open === "note" && this.#note(editor, about);
    if (note && this.#near) note.classList.add("by");
    return [
      ["bar", bar()],
      ["quick", !!this.#near?.when && quick()],
      ["note", note],
      [
        "add",
        this.#open === "add" &&
          h("div", { class: "pop add" }, add("after"), add("inside")),
      ],
      [
        group?.key ?? "",
        group && h("div", { class: "pop" }, choices(editor, group, this.hold)),
      ],
      ["refused", refusal(editor)],
    ];
  }
}

const PANEL = `
:host { display: flex; flex-direction: column; overflow-y: auto; background: var(--canvas-card, #fff); font-size: 12px; }
.tabs { position: sticky; top: 0; z-index: 1; display: flex; align-items: center; gap: 4px; height: 40px; padding: 0 8px; background: var(--canvas-card, #fff); border-bottom: 1px solid var(--canvas-line, #e4e4df); }
.tabs button { border: 0; padding: 4px 10px; font-weight: 500; color: var(--canvas-muted, #6b6b66); }
.tabs button[aria-selected="true"] { background: var(--canvas-hover, #0000000d); color: inherit; }
.tabs slot { display: flex; margin-left: auto; }
.page { display: grid; gap: 14px; padding: 12px; }
h2 { font-size: 13px; margin: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
h3 { font-size: 11px; margin: 0; font-weight: 600; }
p { margin: 0; }
section, header { display: grid; gap: 6px; min-width: 0; }
label { display: grid; gap: 4px; min-width: 0; font-size: 11px; color: var(--canvas-muted, #6b6b66); }
.wide { grid-column: 1 / -1; }
.fields { display: grid; grid-template-columns: 1fr 1fr; gap: 8px 12px; }
:is(input, select, textarea) { font-size: 12px; color: var(--canvas-foreground, #1d1d1b); }
.small, code { font-size: 11px; }
.crumbs { display: flex; flex-wrap: wrap; align-items: center; gap: 2px; font: 11px ui-monospace, monospace; }
.crumbs button { border: 0; min-height: 20px; padding: 0 4px; font: inherit; color: var(--canvas-muted, #6b6b66); }
.layers button { display: block; width: 100%; border: 0; text-align: left; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font: 11px ui-monospace, monospace; }
.layers button[aria-current] { background: var(--canvas-hover, #0000000d); color: var(--canvas-accent, #6d5dfc); }
pre { margin: 0; overflow-x: auto; font: 11px/1.6 ui-monospace, monospace; }
code { font-family: ui-monospace, monospace; overflow-wrap: anywhere; }
`;

/** Values that say nothing of how an element looks. */
const PLAIN = /^(|none|normal|auto|0px|start|rgba\(0, 0, 0, 0\))$/;

/**
 * What the picked element is and how it looks, and how it is made. A host may
 * add tabs of its own, each an element inside this one with `slot="<key>"`,
 * and something at the end of the tabs with `slot="end"`. A `tab` event says
 * that another was chosen.
 */
export class AtomCanvasInspector extends Drawn {
  /** Of the look, what the host cannot keep a change of. */
  without: string[] = [];
  #tab = "properties";
  #tabs: [string, string][] = [];
  #why: string | null = null;
  // Not drawn anew with the rest: what a host has there may be in use.
  #own = h("div", { hidden: true });

  constructor() {
    super(PANEL);
    this.shadowRoot?.append(this.#own);
  }

  get tab() {
    return this.#tab;
  }
  set tab(tab: string) {
    this.#tab = tab;
    this.#own.hidden = !this.#tabs.some(([key]) => key === tab);
    for (const slot of this.#own.children)
      (slot as HTMLElement).hidden = (slot as HTMLSlotElement).name !== tab;
    this.draw();
  }

  /** The host's own tabs: what each is by, and its name. */
  set tabs(tabs: [string, string][]) {
    this.#tabs = tabs;
    this.#own.replaceChildren(...tabs.map(([name]) => h("slot", { name })));
    this.tab = this.#tab;
  }

  /** Said in place of the element while none can be picked. */
  set why(why: string | null) {
    this.#why = why;
    this.draw();
  }

  protected view(editor: Editor) {
    const s = editor.state;
    const tabs = [
      ["properties", "Properties"],
      ["code", "Code"],
      ...this.#tabs,
    ];
    const strip = h(
      "div",
      { class: "tabs", role: "tablist" },
      ...tabs.map(([key, label]) =>
        h(
          "button",
          {
            type: "button",
            role: "tab",
            "aria-selected": String(key === this.#tab),
            "data-key": `tab ${key}`,
            onclick: () => {
              this.tab = key;
              this.dispatchEvent(
                new CustomEvent("tab", { detail: { tab: key } }),
              );
            },
          },
          label,
        ),
      ),
      h("slot", { name: "end" }),
    );
    const page = (...parts: Child[]) => [
      strip,
      h("div", { class: "page" }, ...parts),
    ];
    if (!this.#own.hidden) return [strip];
    const said = h(
      "p",
      { class: "muted small", role: "status" },
      s.busy ? "Writing…" : s.said,
    );
    if (!s.element)
      return page(
        h("h2", {}, "Nothing is picked"),
        h(
          "p",
          { class: "muted" },
          this.#why ??
            "Click an element on a screen to change it. Double-click words to type over them; drag an element to move it; Shift-click others to change them together.",
        ),
        refusal(editor),
        said,
      );
    if (s.also.length)
      return page(
        h("h2", {}, `${s.also.length + 1} elements`),
        h("p", { class: "muted" }, "A change is made to each of them."),
        refusal(editor),
        ...this.#look(editor),
        said,
      );
    return page(
      this.#head(editor, s.element),
      refusal(editor),
      ...(this.#tab === "code"
        ? this.#code(editor, s.element)
        : [this.#words(editor, s.element), ...this.#look(editor)]),
      said,
    );
  }

  #head(editor: Editor, e: Picked) {
    const at = e.layers.findIndex((l) => l.current);
    const above = e.layers
      .map((l, i) => ({ ...l, i }))
      .filter((l) => l.i < at && l.depth < e.layers[at].depth);
    const whose = within(editor.state);
    const note =
      e.same > 1
        ? `${e.same} of this screen are written here: a change shows on each.`
        : whose && `Written in ${whose}: a change shows wherever that is used.`;
    return h(
      "header",
      {},
      h("h2", {}, e.field ? `${e.name} · ${e.field}` : e.text || e.name),
      h(
        "nav",
        { class: "crumbs", "aria-label": "What holds it" },
        ...above.slice(-4).flatMap((l) => [
          h(
            "button",
            {
              type: "button",
              "data-key": `layer ${l.i}`,
              onclick: () => editor.goto(l.i),
            },
            l.name,
          ),
          "›",
        ]),
        h("span", {}, e.name),
      ),
      note && h("p", { class: "muted small" }, note),
    );
  }

  #words(editor: Editor, e: Picked) {
    const { can } = editor.state;
    const no = can?.words;
    if (e.words == null) return null;
    return h(
      "label",
      {},
      "Text",
      h(
        "textarea",
        {
          rows: 2,
          "data-key": "words",
          disabled: !!no,
          onchange: (ev: Event) =>
            editor.words((ev.target as HTMLTextAreaElement).value),
        },
        e.words,
      ),
      // Once, where the look has the same reason.
      no &&
        no !== can?.look &&
        h("span", { class: "small" }, `Not here: ${no}.`),
    );
  }

  #look(editor: Editor): Child[] {
    const no = editor.state.can?.look;
    if (no) return [h("p", { class: "muted small" }, `Not here: ${no}.`)];
    const field = (g: Group) =>
      g.colour
        ? h(
            "div",
            { class: "wide" },
            h("label", {}, g.label),
            choices(editor, g, this.hold),
          )
        : h(
            "label",
            {},
            g.pixels ? `${g.label} · px` : g.label,
            g.pixels ? pixels(editor, g) : oneOf(editor, g),
          );
    const offered = GROUPS.filter((g) => !this.without.includes(g.key));
    const place = ["width", "height"];
    const section = (title: string, ...fields: Child[]) =>
      h(
        "section",
        { "aria-label": title },
        h("h3", {}, title),
        h("div", { class: "fields" }, ...fields),
      );
    return [
      section(
        "Position and size",
        h("label", {}, "Move X · px", moved(editor, 0)),
        h("label", {}, "Move Y · px", moved(editor, 1)),
        ...offered.filter((g) => place.includes(g.key)).map(field),
      ),
      section(
        "Appearance",
        ...offered.filter((g) => !place.includes(g.key)).map(field),
      ),
    ];
  }

  #code(editor: Editor, e: Picked): Child[] {
    const { can, excerpt } = editor.state;
    const section = (title: string, ...inside: Child[]) =>
      h("section", { "aria-label": title }, h("h3", {}, title), ...inside);
    return [
      section(
        "Layers",
        h(
          "div",
          { class: "layers" },
          ...e.layers.map((l, i) => {
            const b = h(
              "button",
              {
                type: "button",
                "data-key": `tree ${i}`,
                "aria-current": l.current && "true",
                onclick: () => editor.goto(i),
              },
              l.text ? `${l.name}  ${l.text}` : l.name,
            );
            b.style.paddingLeft = `${6 + Math.min(l.depth, 14) * 10}px`;
            return b;
          }),
        ),
      ),
      section(
        "Source",
        h("code", {}, excerpt?.title ?? e.at ?? "This build does not say"),
        excerpt && h("pre", {}, excerpt.lines.join("\n")),
      ),
      section(
        "Classes",
        can && !can.classes
          ? h("input", {
              "aria-label": "Classes",
              value: e.classes,
              "data-key": "classes",
              spellcheck: "false",
              onchange: (ev: Event) =>
                editor.classes((ev.target as HTMLInputElement).value),
            })
          : h("code", {}, e.classes || "None"),
      ),
      section(
        "Styles",
        h(
          "pre",
          {},
          Object.entries(e.look)
            .filter(([, v]) => !PLAIN.test(v))
            .map(
              ([k, v]) =>
                `${k.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)}: ${v};`,
            )
            .join("\n"),
        ),
      ),
    ];
  }
}

for (const [name, type] of [
  ["atom-canvas-toolbar", AtomCanvasToolbar],
  ["atom-canvas-inspector", AtomCanvasInspector],
] as const)
  if (!customElements.get(name)) customElements.define(name, type);

declare global {
  interface HTMLElementTagNameMap {
    "atom-canvas-toolbar": AtomCanvasToolbar;
    "atom-canvas-inspector": AtomCanvasInspector;
  }
}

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

type Child = Node | string | null | undefined | false;
type Props = Record<string, unknown>;

/** An element: `on…` listens, the rest are attributes. */
function h(tag: string, props: Props = {}, ...children: Child[]): HTMLElement {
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
button, input, textarea { font: inherit; color: inherit; }
button { border: 1px solid var(--canvas-line, #e4e4df); background: transparent; border-radius: 6px; min-height: 26px; padding: 2px 8px; cursor: pointer; }
button:hover:not(:disabled) { background: var(--canvas-hover, #0000000d); }
button:disabled { opacity: .45; cursor: default; }
button[aria-pressed="true"], button[aria-expanded="true"] { border-color: var(--canvas-accent, #6d5dfc); box-shadow: 0 0 0 1px var(--canvas-accent, #6d5dfc); }
button.main { background: var(--canvas-accent, #6d5dfc); border-color: transparent; color: #fff; }
:is(button, input, textarea, summary):focus-visible { outline: 2px solid var(--canvas-accent, #6d5dfc); outline-offset: 1px; }
input, textarea { border: 1px solid var(--canvas-line, #e4e4df); border-radius: 6px; background: var(--canvas-card, #fff); padding: 4px 8px; min-width: 0; width: 100%; }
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
    const n = /^-?[\d.]+px$/.test(now)
      ? String(Math.round(Number.parseFloat(now)))
      : "";
    const field = h("input", {
      type: "number",
      min: group.key === "margin" ? null : 0,
      style: "width: 72px",
      "aria-label": `${group.label} in pixels`,
      placeholder: now || "–",
      value: n,
      "data-key": `${group.key} n`,
      disabled: !!no,
      onchange: (e: Event) => {
        const v = (e.target as HTMLInputElement).value;
        editor.look({ [group.key]: v === "" ? null : `${v}px` });
      },
    });
    row.append(field);
  }
  return row;
}

/** Why the last change was not made, and to ask an agent for it. */
function refusal(editor: Editor): Child {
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
abstract class Drawn extends HTMLElement {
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
    if (key)
      [...root.querySelectorAll<HTMLElement>("[data-key]")]
        .find((e) => e.dataset.key === key)
        ?.focus({ preventScroll: true });
  }

  protected abstract view(editor: Editor): Child[];
}

const BAR = `
:host { font-size: 14px; position: absolute; inset: 0; pointer-events: none; overflow: hidden; }
.body { position: absolute; left: 0; top: 0; visibility: hidden; display: grid; gap: 6px; max-width: min(780px, calc(100% - 16px)); }
/* Not seen until the element's place is known, but typed in already: keys
   would go to the board, where some are its tools. */
.body[data-note] { visibility: visible; opacity: 0; }
.body[data-on] { visibility: visible; opacity: 1; }
.body > * { pointer-events: auto; background: var(--canvas-card, #fff); box-shadow: 0 2px 12px #0003; justify-self: start; }
.bar, .pop { display: flex; flex-wrap: wrap; gap: 2px; padding: 4px; border-radius: 8px; border: 1px solid var(--canvas-line, #e4e4df); }
.bar button { border-color: transparent; min-height: 32px; padding: 4px 10px; }
.pop button { min-height: 32px; }
.add { display: grid; gap: 4px; }
.add span { width: 40px; padding-left: 4px; }
.many { align-self: center; padding: 0 8px; font-weight: 600; }
.pop .swatch { width: 32px; min-height: 32px; }
.pop .swatch i { width: 18px; height: 18px; }
.bar .ask { display: inline-flex; align-items: center; gap: 6px; color: var(--canvas-accent, #6d5dfc); font-weight: 600; }
::slotted([slot="agent"]) { display: block; width: 18px; height: 18px; flex: none; }
.note { display: grid; gap: 6px; padding: 8px; width: 320px; max-width: 100%; border-radius: 8px; border: 1px solid var(--canvas-line, #e4e4df); }
.note .row { justify-content: flex-end; }
`;

const cap = (s: string) => s[0].toUpperCase() + s.slice(1);

/** By the element: the changes made most. */
const QUICK = [
  "backgroundColor",
  "color",
  "textAlign",
  "borderRadius",
  "padding",
];

/** A product puts its own mark on what asks its agent, as a child with
 * `slot="agent"`, and its own word for it with `slot="ask"`. */
export class AtomCanvasToolbar extends Drawn {
  #board: AtomCanvas | null = null;
  #rect: Rect | null = null;
  /** Where it was put by the element, and how far from there, in the page's
   * pixels, to be in view. None until it is put. */
  #spot: { above: boolean; dx: number; dy: number } | null = null;
  /** What it was put for. */
  #placed: { element: Picked | null; open: string | null } | null = null;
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
  }

  override connect(editor: Editor, board: AtomCanvas) {
    this.#board = board;
    const signal = super.connect(editor);
    board.addEventListener(
      "box",
      (e) => {
        const d = (e as CustomEvent).detail;
        if (d.key !== editor.state.tile) return;
        this.#rect = d.rect;
        this.#place();
      },
      { signal },
    );
    board.addEventListener("view", () => this.#place(), { signal });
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

  /** Over the element where there is room, else under it, in view as it is
   * picked. From then on it stays there on the board, and leaves the view
   * with it. */
  #place() {
    const board = this.#board;
    const { tile, element, typing } = this.editor?.state ?? {};
    const rect = this.#rect;
    const at = board && tile && element && rect && board.place(tile, rect);
    // Scrolled out of its screen, the element is not seen.
    const seen =
      at &&
      rect.x < board.size[0] &&
      rect.y < board.size[1] &&
      rect.x + rect.width > 0 &&
      rect.y + rect.height > 0;
    this.body.toggleAttribute("data-on", !!seen && !typing);
    if (!at) return;
    const { clientWidth: w, clientHeight: hh } = this;
    const { offsetWidth: mine, offsetHeight: tall } = this.body;
    const y = (above: boolean) =>
      above ? at.y - tall - 10 : at.y + at.height + 10;
    const zoom = board.zoomLevel;
    if (!this.#spot) {
      const above = y(true) >= 8;
      const inView =
        at.x < w && at.y < hh && at.x + at.width > 0 && at.y + at.height > 0;
      const into = (v: number, room: number) =>
        inView ? (Math.max(8, Math.min(room - 8, v)) - v) / zoom : 0;
      this.#spot = {
        above,
        dx: into(at.x, w - mine),
        dy: into(y(above), hh - tall),
      };
    }
    const { above, dx, dy } = this.#spot;
    this.body.style.transform = `translate(${Math.round(at.x + dx * zoom)}px, ${Math.round(y(above) + dy * zoom)}px)`;
  }

  #annotate(open: boolean) {
    this.#open = open ? "note" : null;
    this.#toType = open;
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
    const { element, also, can, tile } = editor.state;
    const about = `${tile} ${element?.selector}`;
    if (element?.ref !== this.#for) {
      this.#for = element?.ref ?? -1;
      // Drawn anew by a change of the source, it is still the one written of.
      if (this.#open !== "note" || about !== this.#about) this.#open = null;
    }
    this.#about = about;
    this.body.toggleAttribute("data-note", this.#open === "note");
    if (element && element !== this.#placed?.element) this.#rect = element.rect;
    if (
      element !== this.#placed?.element ||
      this.#open !== this.#placed?.open
    ) {
      this.#placed = { element, open: this.#open };
      this.#spot = null;
    }
    // Once it is drawn.
    queueMicrotask(() => {
      this.#place();
      if (!this.#toType) return;
      this.#toType = false;
      this.body.querySelector("textarea")?.focus({ preventScroll: true });
    });
    if (!element) return [];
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
          disabled: !!no,
          "data-key": key,
          onclick: run,
        },
        label,
      );
    const open = (key: string, label: string, title: string, no?: Child) =>
      h(
        "button",
        {
          type: "button",
          "data-key": `open ${key}`,
          "aria-expanded": String(this.#open === key),
          disabled: !!no,
          title: no ? `Not here: ${no}` : title,
          onclick: () => {
            this.#open = this.#open === key ? null : key;
            this.draw();
          },
        },
        label,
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
    const quick = QUICK.flatMap((k) => GROUPS.find((g) => g.key === k) ?? []);
    const group = quick.find((g) => g.key === this.#open);
    return [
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
        ...quick.map((g) =>
          open(
            g.key,
            g.key === "color" ? "Colour" : g.label,
            g.label,
            can?.look,
          ),
        ),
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
        editor.asks &&
          h(
            "button",
            {
              type: "button",
              class: "ask",
              "data-key": "annotate",
              "aria-expanded": String(this.#open === "note"),
              title: "Tell the agent what to change here (A)",
              onclick: () =>
                this.#open === "note"
                  ? this.#annotate(false)
                  : editor.annotate(),
            },
            h("slot", { name: "agent" }),
            h("slot", { name: "ask" }, "Annotate"),
          ),
      ),
      this.#open === "note" && this.#note(editor, about),
      this.#open === "add" &&
        h("div", { class: "pop add" }, add("after"), add("inside")),
      group && h("div", { class: "pop" }, choices(editor, group, this.hold)),
      refusal(editor),
    ];
  }
}

const PANEL = `
:host { display: block; overflow-y: auto; background: var(--canvas-card, #fff); }
.body { display: grid; gap: 14px; padding: 14px; align-content: start; }
h2 { font-size: 14px; margin: 0; }
h3 { font-size: 12px; margin: 0; font-weight: 600; }
p { margin: 0; }
section, label { display: grid; gap: 6px; }
.look { display: grid; grid-template-columns: 58px 1fr; gap: 8px; align-items: start; }
.look > span { padding-top: 4px; }
.crumbs { display: flex; flex-wrap: wrap; align-items: center; gap: 2px; }
.crumbs button { border: 0; min-height: 22px; padding: 0 4px; font: 12px ui-monospace, monospace; }
.layers button { display: block; width: 100%; border: 0; text-align: left; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; font: 12px ui-monospace, monospace; }
.layers button[aria-current] { background: var(--canvas-hover, #0000000d); color: var(--canvas-accent, #6d5dfc); }
summary { cursor: pointer; font-size: 12px; font-weight: 600; }
pre { margin: 6px 0 0; overflow-x: auto; font: 12px/1.5 ui-monospace, monospace; }
code { font: 12px ui-monospace, monospace; overflow-wrap: anywhere; }
`;

export class AtomCanvasInspector extends Drawn {
  constructor() {
    super(PANEL);
  }

  protected view(editor: Editor) {
    const s = editor.state;
    const { element: e, can } = s;
    const mod = /Mac|iPhone|iPad/.test(navigator.userAgent) ? "⌘" : "Ctrl+";
    const steps = h(
      "div",
      { class: "row" },
      h(
        "button",
        {
          type: "button",
          "data-key": "undo",
          disabled: !s.undoable || s.busy,
          title: `${mod}Z`,
          onclick: () => editor.undo(),
        },
        "Undo",
      ),
      h(
        "button",
        {
          type: "button",
          "data-key": "redo",
          disabled: !s.redoable || s.busy,
          title: `${mod}Shift+Z`,
          onclick: () => editor.redo(),
        },
        "Redo",
      ),
      h(
        "span",
        { class: "muted small", role: "status" },
        s.busy ? "Writing…" : (s.said ?? ""),
      ),
    );
    const look = () =>
      h(
        "div",
        { class: "look" },
        ...GROUPS.flatMap((g) => [
          h("span", { class: "muted small" }, g.label),
          choices(editor, g, this.hold),
        ]),
      );
    if (!e)
      return [
        h("h2", {}, "Nothing is picked"),
        h(
          "p",
          { class: "muted" },
          "Click an element on a screen to change it. Double-click words to type over them; drag an element to move it; Shift-click others to change them together.",
        ),
        refusal(editor),
        steps,
      ];
    if (s.also.length)
      return [
        h("h2", {}, `${s.also.length + 1} elements`),
        h("p", { class: "muted" }, "A change is made to each of them."),
        steps,
        refusal(editor),
        h(
          "section",
          { "aria-label": "Look" },
          h("h3", {}, "Look"),
          can?.look
            ? h("p", { class: "muted small" }, `Not here: ${can.look}.`)
            : look(),
        ),
      ];
    const whose = within(s);
    const go = (i: number, name: string) =>
      h(
        "button",
        {
          type: "button",
          "data-key": `layer ${i}`,
          onclick: () => editor.goto(i),
        },
        name,
      );
    const current = e.layers.findIndex((l) => l.current);
    const above = e.layers
      .map((l, i) => ({ ...l, i }))
      .filter((l) => l.i < current && l.depth < e.layers[current].depth);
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
          "data-key": key,
          disabled: !can || !!no,
          title: no ? `Not here: ${no}` : title,
          onclick: run,
        },
        label,
      );
    return [
      h(
        "header",
        {},
        h("h2", {}, e.field ? `${e.name} · ${e.field}` : e.name),
        s.excerpt && h("code", { class: "muted" }, s.excerpt.title),
        h(
          "nav",
          { class: "crumbs", "aria-label": "What holds it" },
          ...above.slice(-4).flatMap((l) => [go(l.i, l.name), "›"]),
          h("span", {}, e.name),
        ),
        e.same > 1
          ? h(
              "p",
              { class: "muted small" },
              `${e.same} of this screen are written here: a change shows on each.`,
            )
          : whose &&
              h(
                "p",
                { class: "muted small" },
                `Written in ${whose}: a change shows wherever that is used.`,
              ),
      ),

      steps,
      e.words != null &&
        h(
          "label",
          {},
          h("h3", {}, "Text"),
          h("input", {
            value: e.words,
            "data-key": "words",
            disabled: !!can?.words,
            onchange: (ev: Event) =>
              editor.words((ev.target as HTMLInputElement).value),
          }),
          can?.words &&
            h("span", { class: "muted small" }, `Not here: ${can.words}.`),
        ),
      h(
        "section",
        { "aria-label": "Look" },
        h("h3", {}, "Look"),
        can?.look
          ? h("p", { class: "muted small" }, `Not here: ${can.look}.`)
          : look(),
      ),
      !can?.classes &&
        h(
          "label",
          {},
          h("h3", {}, "Classes"),
          h("input", {
            value: e.classes,
            "data-key": "classes",
            spellcheck: "false",
            onchange: (ev: Event) =>
              editor.classes((ev.target as HTMLInputElement).value),
          }),
        ),
      h(
        "section",
        { "aria-label": "Structure" },
        h("h3", {}, "Structure"),
        h(
          "div",
          { class: "row" },
          act("p duplicate", "Duplicate", `${mod}D`, can?.duplicate, () =>
            editor.duplicate(),
          ),
          act("p group", "Group", `${mod}G`, can?.group, () => editor.group()),
          h(
            "button",
            {
              type: "button",
              "data-key": "p copy",
              title: `${mod}C`,
              onclick: () => editor.copy(),
            },
            "Copy",
          ),
          s.copied &&
            act("p paste", "Paste after", `${mod}V`, can?.after, () =>
              editor.paste(),
            ),
          act("p remove", "Delete", "Delete", can?.remove, () =>
            editor.remove(),
          ),
        ),
        h(
          "div",
          { class: "row" },
          h("span", { class: "muted small" }, "Add after"),
          ...PIECES.map((p) =>
            act(`after ${p}`, p, `A new ${p} after it`, can?.after, () =>
              editor.insert(p, "after"),
            ),
          ),
        ),
        !can?.inside &&
          h(
            "div",
            { class: "row" },
            h("span", { class: "muted small" }, "Add inside"),
            ...PIECES.map((p) =>
              act(`inside ${p}`, p, `A new ${p} inside it`, can?.inside, () =>
                editor.insert(p, "inside"),
              ),
            ),
          ),
      ),
      h(
        "details",
        { "data-key": "layers" },
        h("summary", {}, "Layers"),
        h(
          "div",
          { class: "layers" },
          ...e.layers.map((l, i) => {
            const b = go(i, l.text ? `${l.name}  ${l.text}` : l.name);
            b.style.paddingLeft = `${6 + l.depth * 10}px`;
            b.dataset.key = `tree ${i}`;
            if (l.current) b.setAttribute("aria-current", "true");
            return b;
          }),
        ),
      ),
      s.excerpt &&
        h(
          "details",
          { "data-key": "source" },
          h("summary", {}, "Source"),
          h("pre", {}, s.excerpt.lines.join("\n")),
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

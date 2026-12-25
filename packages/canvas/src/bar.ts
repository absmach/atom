/**
 * `<atom-canvas-bar>`: what is done with the board as a whole, at its foot.
 * How near it is, the last step back and forth, copying, and whether its
 * screens are edited or played. It is as wide in each mode as in the others,
 * so nothing moves as one is chosen.
 */

import type { AtomCanvas, Mode } from "./board";
import type { Editor } from "./editor";
import { Drawn, glyph, h } from "./inspector";

const BAR = `
:host { display: block; min-width: 0; max-width: 100%; }
.body { display: flex; width: fit-content; max-width: 100%; align-items: center; gap: 2px; margin: auto; padding: 4px; overflow-x: auto; scrollbar-width: none; white-space: nowrap; border: 1px solid var(--canvas-line, #e4e4df); border-radius: 99px; background: var(--canvas-card, #fff); box-shadow: 0 1px 2px #0000000d; font-size: 12px; }
button { flex: none; display: inline-flex; align-items: center; justify-content: center; gap: 6px; min-width: 28px; min-height: 28px; padding: 0 12px; border: 0; border-radius: 99px; font-weight: 500; transition: background .12s, color .12s; }
button.icon { padding: 0; }
button:disabled { opacity: .35; }
button[aria-pressed="true"] { box-shadow: none; color: var(--canvas-accent, #6d5dfc); background: color-mix(in srgb, var(--canvas-accent, #6d5dfc) 10%, transparent); }
output { flex: none; width: 48px; text-align: center; font-variant-numeric: tabular-nums; }
output[data-off] { opacity: .35; }
hr { flex: none; width: 1px; height: 16px; margin: 0 4px; border: 0; background: var(--canvas-line, #e4e4df); }
svg { width: 16px; height: 16px; fill: none; stroke: currentColor; stroke-width: 1.9; stroke-linecap: round; stroke-linejoin: round; }
@media (max-width: 767px) { .wide { display: none; } }
`;

/** How elements are moved by hand, which this browser remembers. */
const SWITCHES = {
  free: [
    "Free move",
    "A drag puts an element anywhere, in line with others unless Shift is held; Alt+drag puts it in between them",
  ],
  grid: [
    "Grid",
    "Keep to a grid of 8 pixels as you move or resize; hold Shift not to",
  ],
} as const;
type Switch = keyof typeof SWITCHES;
const KEPT = (key: Switch) => `atom-canvas-${key}`;

const MODES: Partial<Record<Mode, [string, string]>> = {
  edit: ["Edit", "Change what you click on a screen"],
  use: ["Play", "Click through the screens as someone who uses the app"],
  move: ["Move", "Move the board, as with Space held"],
};

export class AtomCanvasBar extends Drawn {
  #board: AtomCanvas | null = null;
  #modes: Mode[] = ["edit", "use"];
  #mode: Mode = "edit";
  #steps: { undo: boolean; redo: boolean } | null = null;

  constructor() {
    super(BAR);
    this.body.setAttribute("role", "toolbar");
    this.body.setAttribute("aria-label", "The canvas");
  }

  /** Those that can be chosen here. A `mode` event asks the host for one. */
  set modes(modes: Mode[]) {
    this.#modes = modes;
    this.draw();
  }

  /** The one that is chosen: the host says so, as it does to the board. */
  get mode() {
    return this.#mode;
  }

  set mode(mode: Mode) {
    this.#mode = mode;
    this.draw();
  }

  /** Whether there is a step back, and forth, where the host knows of more
   * than was done through the editor. */
  set steps(steps: { undo: boolean; redo: boolean } | null) {
    this.#steps = steps;
    this.draw();
  }

  override connect(editor: Editor, board: AtomCanvas) {
    this.#board = board;
    const signal = super.connect(editor, board);
    for (const key of ["free", "grid"] as const) {
      let kept: string | null = null;
      try {
        kept = localStorage.getItem(KEPT(key));
      } catch {
        // Nothing is remembered here.
      }
      board[key] = kept ? kept === "on" : key === "free";
    }
    for (const type of ["zoom", "locked", "grid", "free"])
      board.addEventListener(type, () => this.draw(), { signal });
    return signal;
  }

  protected view(editor: Editor) {
    const board = this.#board;
    if (!board) return [];
    const s = editor.state;
    const mod = /Mac|iPhone|iPad/.test(navigator.userAgent) ? "⌘" : "Ctrl+";
    const away = this.#mode === "use";
    const off = away || !!board.locked;
    const one = !!s.element && !s.also.length;
    const icon = (
      key: string,
      label: string,
      title: string,
      no: boolean,
      run: () => void,
      wide = false,
    ) =>
      h(
        "button",
        {
          type: "button",
          class: wide ? "icon wide" : "icon",
          "data-key": key,
          "aria-label": label,
          title,
          disabled: no,
          onclick: run,
        },
        glyph(key),
      );
    const see = (label: string, title: string, wide: boolean, key?: string) =>
      h(
        "button",
        {
          type: "button",
          class: wide ? "wide" : "",
          "data-key": label,
          title,
          disabled: away || (wide && !board.selected),
          onclick: () => board.fit(key),
        },
        label,
      );
    const turn = (key: Switch, picture: string) =>
      h(
        "button",
        {
          type: "button",
          class: "icon wide",
          "data-key": key,
          "aria-label": SWITCHES[key][0],
          "aria-pressed": String(board[key]),
          title: SWITCHES[key].join(": "),
          disabled: off,
          onclick: () => {
            board[key] = !board[key];
            try {
              localStorage.setItem(KEPT(key), board[key] ? "on" : "off");
            } catch {
              // It is kept until the page is left.
            }
          },
        },
        glyph(picture),
      );
    // Its keys go on from there.
    const then = (run: () => void) => () => {
      board.focus({ preventScroll: true });
      run();
    };
    return [
      icon("less", "Zoom out", "Zoom out", away, () => board.zoom(0.8), true),
      h(
        "output",
        { class: "wide", "data-off": away, "aria-label": "Zoom" },
        `${Math.round(board.zoomLevel * 100)}%`,
      ),
      icon("add", "Zoom in", "Zoom in", away, () => board.zoom(1.25), true),
      icon(
        "undo",
        "Undo",
        `Undo (${mod}Z)`,
        off || s.busy || !(this.#steps?.undo ?? s.undoable),
        then(() => editor.undo()),
      ),
      icon(
        "redo",
        "Redo",
        `Redo (${mod}Shift+Z)`,
        off || s.busy || !(this.#steps?.redo ?? s.redoable),
        then(() => editor.redo()),
      ),
      icon(
        "duplicate",
        "Copy",
        `Copy the element (${mod}C)`,
        off || !one,
        then(() => editor.copy()),
        true,
      ),
      icon(
        "paste",
        "Paste after",
        `Paste it after the picked element, on any screen (${mod}V)`,
        off || !one || !s.copied,
        then(() => editor.paste()),
        true,
      ),
      turn("free", "move"),
      turn("grid", "grid"),
      see("Fit", "Show every screen", false),
      see("This screen", "Show the chosen screen", true, board.selected ?? ""),
      h("hr"),
      ...this.#modes.map((mode) => {
        const [label, title] = MODES[mode] ?? [mode, ""];
        return h(
          "button",
          {
            type: "button",
            "data-key": mode,
            "aria-pressed": String(mode === this.#mode),
            title,
            onclick: () =>
              this.dispatchEvent(new CustomEvent("mode", { detail: { mode } })),
          },
          glyph(mode),
          label,
        );
      }),
    ];
  }
}

if (!customElements.get("atom-canvas-bar"))
  customElements.define("atom-canvas-bar", AtomCanvasBar);

declare global {
  interface HTMLElementTagNameMap {
    "atom-canvas-bar": AtomCanvasBar;
  }
}

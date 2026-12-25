/**
 * `<atom-canvas>`: the screens of an app on one board. Plain DOM, so any page
 * can use it: Studio through React, Atomic from a LiveView hook.
 *
 * Smooth by keeping work out of the frame: the board moves by one transform,
 * written once a frame; nothing is measured while it moves; only screens in
 * view are live, a few at a time, and the rest show a picture.
 */

import {
  type Draft,
  type Element,
  type FromPage,
  type Pin,
  type Rect,
  type Snapshot,
  type ToPage,
  VERSION,
  without,
} from "./protocol";

export type * from "./protocol";

export type Tile = {
  key: string;
  title: string;
  /** Its address; none when it cannot be opened, with why. */
  src: string | null;
  why?: string;
  /** What is wrong with it, in a word or two beside its title. */
  alert?: string;
  /** What is at work on it, in a word or two beside its title. */
  work?: string;
  /** What it looked like, to show while it is not live. */
  picture?: string | null;
  /** The app changed since: rather live, when there is room. */
  dated?: boolean;
  /** How it is now, in the host's own words: `pictured` gives them back. */
  version?: string;
};

/** Whether its picture is as good as the page, to look at. */
const pictured = (t: Tile) => !!t.picture && !t.dated;

/** What the pointer does on a screen: moves the board, changes elements by
 * hand, uses the app, or points at an element. */
export type Mode = "move" | "edit" | "use" | "point";

/** Nothing is done on the screens but moving about: with them blurred, or
 * clear, for someone who tries the theme on them. */
export type Lock = "blur" | "clear" | null;

/** How smooth it was while it moved: frames, those over 20 ms, the worst. */
export type Smooth = { frames: number; slow: number; worst: number };

type Live = {
  frame: HTMLIFrameElement;
  ready: boolean;
  /** Its page is drawn, and seen: until then the picture lies over it. */
  shown?: boolean;
  /** It has answered. */
  heard?: boolean;
  /** It is out of view, where a browser does not draw it. */
  away?: boolean;
  /** When it was last in view. */
  seen: number;
  /** It is out of date: what is to be loaded in its place, and as what. */
  stale?: { src: string; parts?: number; scroll?: [number, number] };
  /** Its page can give no picture. */
  plain?: boolean;
  /** The page loading behind it, what that said, and whether it is drawn. */
  next?: { frame: HTMLIFrameElement; told?: Ready; drawn?: boolean };
};
type Ready = Extract<FromPage, { type: "ready" }>;

const GAP = 160;
const HEAD = 40;
/** The height of a title over its screen: the display's pixels, at any zoom. */
const TITLE = 28;
/** What is left free around one screen in view, and around several. */
const AROUND = { one: 12, many: 32 };
/** How much of a screen is in view, at least, when it is as wide as the board. */
const SEEN = 0.75;
/** How far the board goes for what the wheel turned: a little less than a page
 * scrolls, as there is more to go past. */
const PAN = 0.6;
/** A wheel's pixels, or lines, that make the board e times as near. */
const NEARER = { pixels: 500, lines: 33 };
/** The most of them that count at a time: a mouse's one notch is over 100. */
const NOTCH = 60;
/** The dots behind the screens: this far apart, or twice that. */
const DOTS = 18;

/** How many times as near one event of a wheel makes the board. */
const nearer = (by: number, lines: boolean) => {
  const most = lines ? NOTCH / 15 : NOTCH;
  return Math.exp(
    -Math.min(most, Math.max(-most, by)) /
      (lines ? NEARER.lines : NEARER.pixels),
  );
};
const STYLE = `
:host { display: block; position: relative; overflow: hidden; contain: strict; background: var(--canvas-background, #f1f1ee); color: var(--canvas-foreground, #1d1d1b); font: 13px/1.4 system-ui, sans-serif; touch-action: none; user-select: none; }
:host(:focus-visible) { outline: 2px solid var(--canvas-accent, #6d5dfc); outline-offset: -2px; }
/* It moves with the board as a layer, by less than a dot's distance, and is
   drawn anew only as that changes. */
.dots { position: absolute; inset: -${DOTS * 2}px; pointer-events: none; will-change: transform; background-image: radial-gradient(circle, var(--canvas-dot, color-mix(in srgb, var(--canvas-foreground, #1d1d1b) 16%, transparent)) 1px, transparent 1.5px); }
.board { position: absolute; left: 0; top: 0; transform-origin: 0 0; will-change: transform; }
/* WebKit draws what may move once, at its own size, and stretches it: at
   rest, a screen shown larger than that is drawn anew, sharp. */
:host([data-sharp]) .board, :host([data-sharp]) iframe { will-change: auto; }
.tile { position: absolute; }
/* Titles and pins, over the board and not on it: they stay the size to read,
   and WebKitGTK would draw them small and stretch them. A zoom under way
   scales them all a little, between the times --z becomes the board's own.
   Each begins and ends on a whole pixel of the display, --px, or its words
   are drawn between two and look blurred. */
.over { position: absolute; left: 0; top: 0; transform-origin: 0 0; will-change: transform; pointer-events: none; }
.over > * { position: absolute; left: round(var(--x) * var(--z) * 1px, var(--px, 1px)); top: round(var(--y) * var(--z) * 1px, var(--px, 1px)); pointer-events: auto; cursor: pointer; }
.head { box-sizing: border-box; width: calc(var(--w) * var(--z) * 1px); height: round(1.4em + 10px, var(--px, 1px)); translate: 0 -100%; display: flex; align-items: baseline; gap: 8px; padding: 4px 0 6px; font-size: min(13px, calc(80px * var(--z))); font-weight: 500; line-height: 1.4; white-space: nowrap; overflow: hidden; }
.head small { font-size: inherit; font-weight: 400; color: var(--canvas-muted, #6b6b66); }
.head .alert { color: var(--canvas-alert, #c22f2f); }
.head .work { color: var(--canvas-accent, #6d5dfc); }
.head .work::before { content: ""; display: inline-block; width: .55em; height: .55em; margin-right: .4em; border-radius: 50%; background: currentColor; }
.head .work { animation: work 1.6s ease-in-out infinite; }
.over > .work { width: calc(var(--w) * var(--z) * 1px); height: calc(var(--h) * var(--z) * 1px); overflow: hidden; border-radius: 6px; pointer-events: none; background: color-mix(in srgb, var(--canvas-accent, #6d5dfc) 6%, transparent); box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--canvas-accent, #6d5dfc) 35%, transparent); }
/* A pane of light that goes over the element, then rests. */
.over > .work::before { content: ""; position: absolute; inset: -20% auto -20% 0; width: 55%; background: linear-gradient(105deg, transparent, color-mix(in srgb, var(--canvas-accent, #6d5dfc) 14%, transparent) 25%, #ffffff8c 50%, color-mix(in srgb, var(--canvas-accent, #6d5dfc) 20%, transparent) 62%, transparent 88%); backdrop-filter: blur(1.5px); translate: -140%; transform: skewX(-14deg); animation: glass 3.6s ease-in-out infinite; animation-delay: var(--since, 0s); }
@keyframes work { 50% { opacity: .35; } }
@keyframes glass { 0% { translate: -140%; opacity: 0; } 6% { opacity: 1; } 44%, 100% { translate: 240%; opacity: 0; } }
@media (prefers-reduced-motion: reduce) { .head .work, .over > .work::before { animation: none; } }
/* An edge, not a blurred shadow: WebKitGTK draws a hundred of those again
   on every frame of a pan, a slow frame in twenty. */
.screen { position: absolute; inset: 0; contain: strict; border-radius: 10px; overflow: hidden; background: var(--canvas-card, #fff); box-shadow: 0 0 0 1px var(--canvas-line, #e4e4df); }
.tile[aria-selected="true"] .screen { outline: 4px solid var(--canvas-accent, #6d5dfc); }
iframe { position: absolute; z-index: 1; inset: 0; will-change: transform; width: 100%; height: 100%; border: 0; pointer-events: none; background: #fff; }
.tile[aria-selected="true"][data-mode="use"] iframe, .tile[aria-selected="true"][data-mode="point"] iframe { pointer-events: auto; }
/* Over a page until that is drawn: it is white before. */
.picture, .none { z-index: 2; background: var(--canvas-card, #fff); }
.tile[data-live] .picture, .tile[data-live] .none { display: none; }
.picture { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; object-position: top; }
.none { position: absolute; inset: 0; display: grid; place-items: center; padding: 48px; text-align: center; font-size: 28px; color: var(--canvas-muted, #6b6b66); }
/* An agent is changing the screens: seen, moved about, and nothing more. */
:host([data-locked="blur"]) .screen { filter: blur(calc(3px / var(--z, 1))) saturate(.85); }
.cover { position: absolute; z-index: 3; inset: 0; cursor: pointer; }
.tile[aria-selected="true"][data-mode="use"] .cover, .tile[aria-selected="true"][data-mode="point"] .cover { display: none; }
.tile[data-mode="edit"] .cover { cursor: var(--cursor, default); }
.tile[data-typing] iframe { pointer-events: auto; }
.tile[data-typing] .cover { display: none; }
.shield { position: absolute; inset: 0; display: none; cursor: grab; z-index: 4; }
:host([data-panning]) .shield { display: block; }
:host([data-panning]) .shield:active { cursor: grabbing; }
.pin { width: 26px; height: 26px; margin: -13px 0 0 -13px; padding: 0; border: 0; border-radius: 50% 50% 50% 4px; background: var(--canvas-accent, #6d5dfc); color: #fff; display: grid; place-items: center; font: 600 12px/1 system-ui, sans-serif; scale: min(1, calc(6 * var(--z))); box-shadow: 0 1px 4px #0004; }
.pin[data-done] { background: var(--canvas-muted, #6b6b66); }
`;

/** Put a title or a pin at a place of the board. */
const put = (el: HTMLElement, x: number, y: number) => {
  el.style.setProperty("--x", String(x));
  el.style.setProperty("--y", String(y));
};

export class AtomCanvas extends HTMLElement {
  /** What the page's half answers to. */
  token = "";
  /** The size each screen is drawn at. */
  size: [number, number] = [1280, 800];
  /** How many screens are live at once, the selected one among them, where the
   * others have a picture to show. */
  capacity = 4;
  /** How many are, where they have none. */
  most = 12;
  /** Whether live pages without a picture, or with an old one, are asked for
   * theirs: `pictured` tells of each, for the host to keep and to give. */
  pictures = false;
  /** How many load at the same time. */
  loading = 3;

  #tiles: Tile[] = [];
  #at = new Map<string, { x: number; y: number }>();
  #nodes = new Map<string, HTMLElement>();
  #live = new Map<string, Live>();
  #selected: string | null = null;
  #mode: Mode = "move";
  /** The mode it was given, for when it is not locked. */
  #given: Mode = "move";
  #locked: Lock = null;
  #pins: Pin[] = [];
  /** Where what is pinned is, by screen. */
  #rects = new Map<string, Record<string, Rect | null>>();
  #view = { x: 0, y: 0, zoom: 0.25 };
  #frame = 0;
  #board: HTMLDivElement;
  #over: HTMLDivElement;
  #dots: HTMLElement;
  #free = false;
  #heads = new Map<string, HTMLElement>();
  #smooth: Smooth = { frames: 0, slow: 0, worst: 0 };
  #last = 0;
  #moving = 0;
  #watch = 0;
  #gliding = 0;
  #settle = 0;
  #zoomed = 0;
  #told = 0;
  /** The zoom that titles and pins are drawn for. */
  #drawn = 0;
  #size = { width: 0, height: 0 };
  #fitted = false;
  /** Where a press on a screen that was not live yet goes once it is. */
  #pressed: { key: string; x: number; y: number } | null = null;
  #typing: string | null = null;
  /** The page that is asked for its picture, and as which. */
  #asked: { id: number; key: string; tile: Tile; late: number } | null = null;
  #quiet = 0;
  /** The screen that is pressed or dragged on. */
  #held: string | null = null;
  /** The theme's values that every page shows and no source has yet. */
  #theme: Record<string, string> = {};
  /** What lies over every page; null where the source is written. */
  #drafts: Draft[] | null = null;
  #snapshot = 0;
  #snapshots = new Map<number, (snapshot: Snapshot | null) => void>();

  constructor() {
    super();
    const root = this.attachShadow({ mode: "open" });
    const style = document.createElement("style");
    style.textContent = STYLE;
    this.#board = document.createElement("div");
    this.#board.className = "board";
    this.#over = document.createElement("div");
    this.#over.className = "over";
    const shield = document.createElement("div");
    shield.className = "shield";
    this.#dots = document.createElement("div");
    this.#dots.className = "dots";
    root.append(style, this.#dots, this.#board, this.#over, shield);
    this.#listen();
  }

  connectedCallback() {
    this.setAttribute("role", "application");
    this.setAttribute("aria-roledescription", "canvas");
    if (!this.hasAttribute("tabindex")) this.tabIndex = 0;
    addEventListener("message", this.#heard);
    new ResizeObserver(([e]) => {
      this.#size = { width: e.contentRect.width, height: e.contentRect.height };
      if (!this.#fitted && this.#tiles.length) this.fit();
      else this.#paint();
    }).observe(this);
  }

  disconnectedCallback() {
    removeEventListener("message", this.#heard);
    cancelAnimationFrame(this.#frame);
    clearTimeout(this.#asked?.late);
    clearTimeout(this.#quiet);
  }

  get tiles() {
    return this.#tiles;
  }

  /** The screens to show. A screen kept by key keeps its frame. */
  set tiles(tiles: Tile[]) {
    const old = new Map(this.#tiles.map((t) => [t.key, t]));
    this.#tiles = tiles;
    const columns = Math.max(1, Math.round(Math.sqrt(tiles.length * 1.2)));
    const [w, h] = this.size;
    tiles.forEach((t, i) => {
      this.#at.set(t.key, {
        x: (i % columns) * (w + GAP),
        y: Math.floor(i / columns) * (h + GAP + HEAD),
      });
    });
    for (const [key, node] of this.#nodes) {
      if (!tiles.some((t) => t.key === key)) {
        node.remove();
        this.#nodes.delete(key);
        this.#heads.get(key)?.remove();
        this.#heads.delete(key);
        this.#drop(key);
      }
    }
    for (const t of tiles) {
      const was = old.get(t.key);
      const live = this.#live.get(t.key);
      if (was && was.src !== t.src) {
        if (t.src && live?.ready) this.#outdate(live, { src: t.src });
        else this.#drop(t.key);
      }
      this.#node(t);
    }
    if (!tiles.some((t) => t.key === this.#selected)) this.#selected = null;
    if (!this.#fitted && this.#size.width) this.fit();
    this.#paint();
    this.#picture();
  }

  /** What is done on the screens now: only moving about while it is locked. */
  get mode() {
    return this.#mode;
  }

  set mode(mode: Mode) {
    this.#given = mode;
    this.#as(this.#locked ? "move" : mode);
  }

  get locked() {
    return this.#locked;
  }

  /** Let nobody pick, change or use a screen for as long as an agent changes
   * them: what they did would be on what is about to be replaced. */
  set locked(locked: Lock) {
    if (locked === this.#locked) return;
    this.#locked = locked;
    if (locked) this.dataset.locked = locked;
    else delete this.dataset.locked;
    this.#as(locked ? "move" : this.#given);
    this.#emit("locked", { locked });
  }

  #as(mode: Mode) {
    if (mode === this.#mode) return;
    this.#mode = mode;
    for (const node of this.#nodes.values()) node.dataset.mode = mode;
    this.#tell("pick", { on: mode === "point" });
    for (const key of this.#live.keys()) this.#hands(key);
  }

  get selected() {
    return this.#selected;
  }

  set selected(key: string | null) {
    if (key === this.#selected) return;
    if (this.#selected) {
      this.#tell("pick", { on: false });
      if (this.#mode === "edit") this.say({ type: "goto", to: "none" });
    }
    this.#selected = key;
    for (const [k, node] of this.#nodes)
      node.setAttribute("aria-selected", String(k === key));
    this.#tell("pick", { on: this.#mode === "point" });
    this.#sendPins();
    this.#paint();
    this.#emit("select", { key });
  }

  /** What is pinned, on any screen: shown on the selected one, and work on
   * every live one. `rects` tells where each is, or null where it is not. */
  set pins(pins: Pin[]) {
    this.#pins = pins;
    this.#sendPins();
  }

  /** How smooth it was since this was last read. */
  smooth(): Smooth {
    const s = this.#smooth;
    this.#smooth = { frames: 0, slow: 0, worst: 0 };
    return s;
  }

  /** Say something to the selected screen's page. */
  say(message: ToPage, key = this.#selected) {
    const live = key ? this.#live.get(key) : undefined;
    if (!live?.ready) return;
    // WebKit lets no page of another origin take the keyboard by itself: it is
    // handed over, and comes back when there is nothing to type in.
    if (
      message.type === "type" ||
      (message.type === "point" && message.kind === "double")
    )
      live.frame.focus();
    this.#post(live.frame, message);
  }

  #post(frame: HTMLIFrameElement, message: ToPage) {
    frame.contentWindow?.postMessage(
      { atom: "canvas", v: VERSION, token: this.token, ...message },
      frame.src ? new URL(frame.src).origin : "*",
    );
  }

  /** Show every screen with these values of the theme's variables, by name:
   * the ones there are now, until they are written or others are tried. */
  get theme() {
    return this.#theme;
  }

  set theme(values: Record<string, string>) {
    this.#theme = values;
    for (const key of this.#live.keys())
      this.say({ type: "theme", values }, key);
  }

  /** The source has these now. */
  themed(names: string[]) {
    this.#theme = without(this.#theme, names);
    for (const key of this.#live.keys())
      this.say({ type: "themed", names }, key);
  }

  /** Show these over the pages, each where its element is, and no others: for
   * a host that keeps drafts over a build, also when someone else changed
   * them. A page's half needs `drafts` for it: see `page/drafts.js`. */
  get drafts() {
    return this.#drafts ?? [];
  }

  set drafts(drafts: Draft[]) {
    this.#drafts = drafts;
    for (const key of this.#live.keys())
      this.say({ type: "drafts", drafts }, key);
  }

  /** How the element at `at` looks on a screen without any draft, to `paste`
   * a copy of it elsewhere; null where a live screen does not say. */
  async snapshot(at: string, key = this.#selected): Promise<Snapshot | null> {
    if (!key || !this.#live.get(key)?.ready) return null;
    const id = ++this.#snapshot;
    const answer = await new Promise<Snapshot | null>((done) => {
      this.#snapshots.set(id, done);
      setTimeout(done, 3000, null);
      this.say({ type: "snapshot", id, at }, key);
    });
    this.#snapshots.delete(id);
    return answer;
  }

  /** Whether a screen's elements are changed by hand, and at what zoom. */
  #hands(key: string) {
    const on = this.#mode === "edit";
    const free = this.#free;
    this.say({ type: "edit", on, zoom: this.#view.zoom, free }, key);
  }

  /** Whether a drag moves an element to anywhere, and not in between others.
   * With Alt held it does the other of the two. */
  get free() {
    return this.#free;
  }

  set free(on: boolean) {
    if (on === this.#free) return;
    this.#free = on;
    this.#handles();
    this.#emit("free", { on });
  }

  /** Where a part of a screen is on this element, from the page's pixels. */
  place(key: string, rect: Rect): Rect | null {
    const at = this.#at.get(key);
    if (!at) return null;
    const { x, y, zoom } = this.#view;
    return {
      x: x + (at.x + rect.x) * zoom,
      y: y + (at.y + rect.y) * zoom,
      width: rect.width * zoom,
      height: rect.height * zoom,
    };
  }

  /** The page's pixels under a point of the window. */
  #inPage(key: string, e: { clientX: number; clientY: number }) {
    const box = this.getBoundingClientRect();
    const at = this.#at.get(key) ?? { x: 0, y: 0 };
    const { x, y, zoom } = this.#view;
    return {
      x: (e.clientX - box.left - x) / zoom - at.x,
      y: (e.clientY - box.top - y) / zoom - at.y,
    };
  }

  /** Load a screen again, as after its source changed. */
  reload(key: string) {
    this.#drop(key);
    this.#paint();
  }

  /** Every screen in view, or one. */
  fit(key?: string) {
    const { width, height } = this.#size;
    if (!width || !this.#tiles.length) return;
    this.#fitted = true;
    const [w, h] = this.size;
    const boxes = (key ? [key] : this.#tiles.map((t) => t.key)).map((k) =>
      this.#at.get(k),
    );
    const xs = boxes.flatMap((b) => (b ? [b.x, b.x + w] : []));
    const ys = boxes.flatMap((b) => (b ? [b.y, b.y + h] : []));
    const box = {
      x: Math.min(...xs),
      y: Math.min(...ys),
      w: Math.max(...xs) - Math.min(...xs),
      h: Math.max(...ys) - Math.min(...ys),
    };
    const free = 2 * (boxes.length > 1 ? AROUND.many : AROUND.one);
    const wide = (width - free) / box.w;
    const high = (height - TITLE - free) / box.h;
    // One is as wide as the board, though a little of its foot is out of view:
    // the wheel brings that.
    const most = boxes.length === 1 && high >= wide * SEEN;
    const zoom = Math.min(2, wide, most ? wide : high);
    const top = Math.max(TITLE + free / 2, (height + TITLE - box.h * zoom) / 2);
    this.#glide({
      zoom,
      x: (width - box.w * zoom) / 2 - box.x * zoom,
      y: top - box.y * zoom,
    });
  }

  /** Of a move of the board, as much as brings more of a screen in view. */
  #toward(key: string, dx: number, dy: number) {
    const [w, h] = this.size;
    const at = this.place(key, { x: 0, y: 0, width: w, height: h });
    if (!at) return [0, 0] as const;
    const some = (by: number, start: number, end: number, room: number) =>
      by > 0
        ? Math.min(by, Math.max(0, end + AROUND.one - room))
        : Math.max(by, Math.min(0, start - AROUND.one));
    return [
      some(dx, at.x, at.x + at.width, this.#size.width),
      some(dy, at.y - TITLE, at.y + at.height, this.#size.height),
    ] as const;
  }

  /** Go to a view in a few frames, unless people asked for less motion. */
  #glide(to: { x: number; y: number; zoom: number }) {
    cancelAnimationFrame(this.#gliding);
    const from = { ...this.#view };
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (still || !this.isConnected) {
      this.#view = to;
      this.#draw();
      this.#handles();
      return;
    }
    const start = performance.now();
    const step = (now: number) => {
      const t = Math.min(1, (now - start) / 220);
      const k = 1 - (1 - t) ** 3;
      // Zoom on a log scale, so that it feels even.
      const zoom = from.zoom * (to.zoom / from.zoom) ** k;
      const at = (a: number, b: number) => a + (b - a) * k;
      this.#view = { zoom, x: at(from.x, to.x), y: at(from.y, to.y) };
      this.#draw();
      if (t < 1) this.#gliding = requestAnimationFrame(step);
      else this.#handles();
    };
    this.#gliding = requestAnimationFrame(step);
  }

  /** Zoom to a level about the middle: 1 is the screens' own size. */
  zoomTo(zoom: number) {
    this.zoom(zoom / this.#view.zoom);
  }

  /** Zoom by `factor` about a point of the element, its middle by default. */
  zoom(factor: number, at?: { x: number; y: number }) {
    const p = at ?? { x: this.#size.width / 2, y: this.#size.height / 2 };
    const v = this.#view;
    const zoom = Math.min(2, Math.max(0.03, v.zoom * factor));
    const k = zoom / v.zoom;
    this.#view = { zoom, x: p.x - (p.x - v.x) * k, y: p.y - (p.y - v.y) * k };
    this.setAttribute("data-zooming", "");
    clearTimeout(this.#zoomed);
    this.#zoomed = window.setTimeout(() => {
      this.removeAttribute("data-zooming");
      this.#paint();
      this.#handles();
    }, 160);
    this.#draw();
  }

  get zoomLevel() {
    return this.#view.zoom;
  }

  /** Where the board is: its offset and zoom. */
  get view() {
    return { ...this.#view };
  }

  /** Go back to a view seen before, rather than every screen. */
  look(view: { x: number; y: number; zoom: number }) {
    const ok = [view.x, view.y, view.zoom].every(Number.isFinite);
    if (!ok || view.zoom <= 0) return;
    this.#fitted = true;
    this.#view = { ...view, zoom: Math.min(2, Math.max(0.03, view.zoom)) };
    this.#draw();
    this.#handles();
  }

  /** Handles in the pages keep their size, at whatever zoom it came to. */
  #handles() {
    if (this.#mode === "edit")
      for (const key of this.#live.keys()) this.#hands(key);
  }

  #emit(type: string, detail: unknown) {
    this.dispatchEvent(new CustomEvent(type, { detail }));
  }

  #tell(type: "pick", m: { on: boolean }) {
    this.say({ type, ...m });
  }

  #pinned(p: Pin, key: string) {
    return p.tile === key && (key === this.#selected || !!p.working);
  }

  #sendPins(keys: Iterable<string> = this.#live.keys()) {
    for (const key of keys) {
      const pins = this.#pins.filter((p) => this.#pinned(p, key));
      // Told only of an end to what it was told of.
      if (!pins.length && !this.#rects.has(key)) continue;
      this.say({ type: "pins", pins }, key);
      if (!pins.length) this.#rects.delete(key);
    }
    this.#placePins();
  }

  #node(t: Tile) {
    let node = this.#nodes.get(t.key);
    if (!node) {
      node = document.createElement("div");
      node.className = "tile";
      node.dataset.key = t.key;
      node.dataset.mode = this.#mode;
      node.setAttribute("aria-selected", "false");
      node.innerHTML = `<div class="screen"><div class="cover"></div></div>`;
      this.#board.append(node);
      this.#nodes.set(t.key, node);
      const head = document.createElement("div");
      head.className = "head";
      head.dataset.key = t.key;
      this.#over.append(head);
      this.#heads.set(t.key, head);
    }
    const [w, h] = this.size;
    const at = this.#at.get(t.key) ?? { x: 0, y: 0 };
    Object.assign(node.style, {
      left: `${at.x}px`,
      top: `${at.y}px`,
      width: `${w}px`,
      height: `${h}px`,
    });
    const head = this.#heads.get(t.key) as HTMLElement;
    put(head, at.x, at.y);
    head.style.setProperty("--w", String(w));
    head.textContent = t.title;
    if (!t.src && t.why) {
      const small = document.createElement("small");
      small.textContent = t.why;
      head.append(small);
    }
    for (const name of ["alert", "work"] as const) {
      if (!t[name]) continue;
      const small = document.createElement("small");
      small.className = name;
      small.textContent = t[name];
      head.append(small);
    }
    const screen = node.querySelector(".screen") as HTMLElement;
    const had = [...screen.querySelectorAll(".picture, .none")];
    // The same one again would be read anew, and be blank meanwhile.
    if (t.picture && had[0]?.getAttribute("src") === t.picture) return;
    const gone = () => {
      for (const old of had) old.remove();
    };
    if (t.picture) {
      const still = Object.assign(document.createElement("img"), {
        className: "picture",
        // Drawn with the rest of the screen, and not a moment later.
        decoding: "sync",
        alt: "",
      });
      // Under the one before, till it is there to be seen.
      still.onload = still.onerror = gone;
      still.src = t.picture;
      screen.prepend(still);
      return;
    }
    gone();
    const none = document.createElement("div");
    none.className = "none";
    none.textContent = t.src ? "" : (t.why ?? "");
    screen.prepend(none);
  }

  #drop(key: string) {
    const live = this.#live.get(key);
    // What was picked on it goes with it.
    if (live) this.#emit("selected", { key, element: null });
    if (key === this.#asked?.key) this.#later();
    live?.frame.remove();
    live?.next?.frame.remove();
    this.#nodes.get(key)?.removeAttribute("data-live");
    this.#live.delete(key);
    if (this.#rects.delete(key)) this.#placePins();
  }

  /** Count the frames while it moves, and how long each took. */
  #measure() {
    this.#later();
    this.#moving = performance.now();
    if (this.#watch) return;
    this.removeAttribute("data-sharp");
    const tick = (now: number) => {
      if (this.#last) {
        const took = now - this.#last;
        this.#smooth.frames++;
        if (took > 20) this.#smooth.slow++;
        this.#smooth.worst = Math.max(this.#smooth.worst, took);
      }
      this.#last = now;
      if (now - this.#moving > 300) {
        this.#watch = 0;
        this.#last = 0;
        this.toggleAttribute("data-sharp", this.#view.zoom > 1);
        return;
      }
      this.#watch = requestAnimationFrame(tick);
    };
    this.#watch = requestAnimationFrame(tick);
  }

  /** After input: the board moves. */
  #draw() {
    this.#measure();
    this.#paint();
  }

  /** Move the board, and decide which screens are live: once a frame. */
  #paint() {
    if (this.#frame) return;
    this.#frame = requestAnimationFrame((now) => {
      this.#frame = 0;
      const { zoom } = this.#view;
      // At rest on whole pixels of the display: see `.over`.
      const dots = window.devicePixelRatio || 1;
      const whole = (at: number) =>
        this.hasAttribute("data-zooming") ? at : Math.round(at * dots) / dots;
      const [x, y] = [whole(this.#view.x), whole(this.#view.y)];
      this.#board.style.transform = `translate(${x}px, ${y}px) scale(${zoom})`;
      if (zoom !== this.#told) {
        this.#told = zoom;
        this.#emit("zoom", { zoom });
      }
      this.#emit("view", { ...this.#view });
      const apart = DOTS * 2 ** (((Math.log2(zoom) % 1) + 1) % 1);
      const from = (at: number) => ((at % apart) + apart) % apart;
      this.#dots.style.backgroundSize = `${apart}px ${apart}px`;
      this.#dots.style.transform = `translate(${from(x)}px, ${from(y)}px)`;
      // One property, which titles and pins read: no style per screen. In a
      // zoom it waits until they are visibly too large or small.
      const off = Math.abs(Math.log(zoom / this.#drawn)) > Math.log(1.2);
      if (off || (!this.hasAttribute("data-zooming") && zoom !== this.#drawn)) {
        this.#drawn = zoom;
        this.#over.style.setProperty("--z", String(zoom));
        this.#over.style.setProperty("--px", `${1 / dots}px`);
        this.#board.style.setProperty("--z", String(zoom));
      }
      this.#over.style.transform = `translate(${x}px, ${y}px) scale(${zoom / this.#drawn})`;
      this.#choose(now);
    });
  }

  /** Whether screens are too small to be worth live pages, and show their
   * pictures, old ones too; unless all are live anyway. */
  get distant() {
    return (
      this.#view.zoom * this.size[0] <= 160 && this.#tiles.length > this.most
    );
  }

  /** Which screens have frames: those in view, nearest the middle first. */
  #choose(now: number) {
    const { width, height } = this.#size;
    const { x, y, zoom } = this.#view;
    const [w, h] = this.size;
    const middle = { x: (width / 2 - x) / zoom, y: (height / 2 - y) / zoom };
    const view = {
      left: -x / zoom,
      top: -y / zoom,
      right: (width - x) / zoom,
      bottom: (height - y) / zoom,
    };
    const wanted = this.#tiles
      .filter((t) => t.src)
      .map((t) => {
        const at = this.#at.get(t.key) ?? { x: 0, y: 0 };
        const shown =
          at.x < view.right &&
          at.x + w > view.left &&
          at.y < view.bottom &&
          at.y + h > view.top;
        this.#cover(t, !shown);
        const far = Math.hypot(
          at.x + w / 2 - middle.x,
          at.y + h / 2 - middle.y,
        );
        return { t, shown, far: t.key === this.#selected ? -1 : far };
      })
      .filter((c) => c.shown || c.t.key === this.#selected)
      .filter(
        (c) => !this.distant || !c.t.picture || c.t.key === this.#selected,
      )
      .sort((a, b) => a.far - b.far)
      .filter((c, i) => i < this.capacity || !pictured(c.t))
      .slice(0, this.most);
    for (const { t } of wanted) {
      const live = this.#live.get(t.key);
      if (live) live.seen = now;
    }
    // Loading a page takes the main thread too, as frames of the same site
    // share it: none begins while the board moves.
    if (performance.now() - this.#moving < 200) {
      clearTimeout(this.#settle);
      this.#settle = window.setTimeout(() => this.#paint(), 220);
      return;
    }
    const keep = new Set(wanted.map((c) => c.t.key));
    for (const [key] of this.#live) {
      if (!this.#tiles.some((t) => t.key === key && t.src)) this.#drop(key);
    }
    // Out of view or far from its middle, a picture does as well. Kept till
    // there are too many, so that panning back is free.
    const idle = this.#tiles
      .filter((t) => pictured(t) && !keep.has(t.key) && this.#live.has(t.key))
      .sort((a, b) => this.#seen(a.key) - this.#seen(b.key));
    for (const t of idle.slice(0, Math.max(0, this.#live.size - this.capacity)))
      this.#drop(t.key);
    const loading = [...this.#live.values()].filter(
      (l) => !l.ready || (l.next && !l.next.drawn),
    ).length;
    let room = this.loading - loading;
    for (const { t } of wanted) {
      if (room <= 0) break;
      if (this.#live.has(t.key) || !t.src) continue;
      // Those seen longest ago make room.
      if (this.#live.size >= this.most) {
        const old = [...this.#live]
          .filter(([key]) => !keep.has(key))
          .sort((a, b) => a[1].seen - b[1].seen)[0];
        if (!old) break;
        this.#drop(old[0]);
      }
      room--;
      const frame = this.#load(t, t.src);
      this.#live.set(t.key, { frame, ready: false, seen: now });
    }
    // Those out of date load again, what is looked at first.
    const order = wanted.map((c) => c.t.key);
    const first = (key: string) => (order.indexOf(key) + 1 || 1e9) - 1;
    const stale = [...this.#live]
      .filter(([, l]) => l.stale && !l.next)
      .sort(([a], [b]) => first(a) - first(b));
    for (const [key, live] of stale.slice(0, Math.max(0, room))) {
      const t = this.#tiles.find((t) => t.key === key);
      if (t && live.stale) live.next = { frame: this.#load(t, live.stale.src) };
    }
  }

  /** Ask one page after another for its picture, once nothing moved for a
   * while: they share a thread with whoever works on one. */
  #picture(quiet = 400) {
    if (!this.pictures || this.#quiet) return;
    this.#quiet = window.setTimeout(() => {
      this.#quiet = 0;
      if (this.#asked || document.hidden) return;
      if (this.#typing || this.#held) return this.#picture();
      const tile = this.#tiles.find((t) => {
        const live = this.#live.get(t.key);
        return live?.shown && !live.plain && !live.stale && !live.next
          ? !pictured(t)
          : false;
      });
      if (!tile) return;
      const id = performance.now();
      const late = window.setTimeout(() => this.#answered(id, null), 8000);
      this.#asked = { id, key: tile.key, tile, late };
      this.say({ type: "picture", id }, tile.key);
    }, quiet);
  }

  #answered(id: number, picture: string | null) {
    const asked = this.#asked;
    if (asked?.id !== id) return;
    clearTimeout(asked.late);
    this.#asked = null;
    const live = this.#live.get(asked.key);
    if (live && !picture) live.plain = true;
    if (picture)
      this.#emit("pictured", {
        key: asked.key,
        version: asked.tile.version,
        picture,
      });
    this.#picture(100);
  }

  /** The board moves, or the page goes: not now. */
  #later() {
    if (this.#asked) {
      clearTimeout(this.#asked.late);
      this.say({ type: "picture", id: null }, this.#asked.key);
      this.#asked = null;
    }
    clearTimeout(this.#quiet);
    this.#quiet = 0;
    this.#picture();
  }

  #seen(key: string) {
    return this.#live.get(key)?.seen ?? 0;
  }

  /** A page of a screen, under what the screen has. */
  #load(t: Tile, src: string) {
    const frame = document.createElement("iframe");
    frame.title = t.title;
    frame.setAttribute(
      "sandbox",
      "allow-scripts allow-same-origin allow-forms allow-popups",
    );
    frame.addEventListener("load", () => {
      const live = this.#live.get(t.key);
      if (live?.next?.frame === frame) {
        const { parts, scroll } = live.stale ?? {};
        live.stale = undefined;
        this.#post(frame, { type: "hello", behind: { parts, scroll } });
        // One that never says so is still newer than what is shown.
        setTimeout(() => this.#replace(t.key, frame), 5000);
      } else if (live?.frame === frame) {
        live.ready = true;
        // Under a picture there is time until all is quiet; under none, it is
        // seen as soon as something may be on it.
        const behind = t.picture ? {} : { parts: 1 };
        this.say({ type: "hello", behind }, t.key);
        // One without the canvas's half never says so.
        setTimeout(() => !live.heard && this.#show(t.key, live), 1000);
        setTimeout(() => this.#show(t.key, live), 5000);
        this.#paint();
      }
    });
    frame.src = src;
    this.#nodes.get(t.key)?.querySelector(".screen")?.prepend(frame);
    return frame;
  }

  /** Take the picture off a page. */
  #show(key: string, live = this.#live.get(key)) {
    if (!live || live.shown || this.#live.get(key) !== live) return;
    live.shown = true;
    if (!live.away) this.#nodes.get(key)?.setAttribute("data-live", "");
    this.#picture();
  }

  /** Have the picture over a page that is `away`, and for a moment after: a
   * page comes back into view white, before it is drawn there again. */
  #cover(t: Tile, away: boolean) {
    const live = this.#live.get(t.key);
    if (!live || !!live.away === away) return;
    live.away = away;
    const node = this.#nodes.get(t.key);
    if (away) {
      if (pictured(t)) node?.removeAttribute("data-live");
    } else
      setTimeout(() => {
        if (live.shown && !live.away && this.#live.get(t.key) === live)
          node?.setAttribute("data-live", "");
      }, 100);
  }

  /** Have another page in a screen's place, and show this one until then. */
  #outdate(live: Live, by: NonNullable<Live["stale"]>) {
    live.next?.frame.remove();
    live.next = undefined;
    live.stale = by;
    this.#paint();
  }

  /** The page behind a screen is drawn: it takes its place, though not from
   * under a hand. */
  #replace(key: string, frame: HTMLIFrameElement) {
    const live = this.#live.get(key);
    if (live?.next?.frame !== frame) return;
    live.next.drawn = true;
    this.#swap(key);
  }

  #swap(key: string) {
    const live = this.#live.get(key);
    if (!live?.next?.drawn || key === this.#typing || key === this.#held)
      return;
    const { frame, told } = live.next;
    live.frame.remove();
    live.frame = frame;
    live.next = undefined;
    live.plain = false;
    this.#show(key);
    if (key === this.#asked?.key) this.#later();
    if (told) this.#greet(key, told);
    this.#paint();
  }

  /** What every page shows that its source does not say. */
  #dress(frame: HTMLIFrameElement) {
    if (this.#drafts)
      this.#post(frame, { type: "drafts", drafts: this.#drafts });
    if (Object.keys(this.#theme).length)
      this.#post(frame, { type: "theme", values: this.#theme });
  }

  /** A page answered, or took another's place. */
  #greet(key: string, m: Ready) {
    const live = this.#live.get(key);
    if (!live) return;
    if (key === this.#selected) {
      this.#tell("pick", { on: this.#mode === "point" });
    }
    this.#sendPins([key]);
    this.#dress(live.frame);
    this.#picture();
    if (this.#mode === "edit") this.#hands(key);
    this.#emit("ready", {
      key,
      path: m.path,
      marks: m.marks,
      colours: m.colours,
    });
    if (this.#pressed?.key === key) {
      const { x, y } = this.#pressed;
      this.#pressed = null;
      this.say({ type: "point", kind: "down", x, y }, key);
      this.say({ type: "point", kind: "up", x, y }, key);
    }
  }

  #which(source: MessageEventSource | null) {
    for (const [key, live] of this.#live)
      for (const frame of [live.frame, live.next?.frame])
        if (frame && frame.contentWindow === source)
          return { key, live, frame };
    return null;
  }

  #heard = (e: MessageEvent) => {
    const m = e.data as
      | (FromPage & { atom?: string; token?: string; v?: number })
      | null;
    if (m?.atom !== "canvas" || m.token !== this.token) return;
    const from = this.#which(e.source);
    if (!from) return;
    const { key, live, frame } = from;
    // A page of another version would half work: say so, and hear no more.
    if (m.v !== VERSION) {
      this.#show(key, live);
      if (m.type === "ready")
        this.#emit("outdated", { key, page: m.v ?? null, board: VERSION });
      return;
    }
    if (m.type === "stale") {
      const to = new URL(m.path, frame.src);
      if (to.origin !== new URL(frame.src).origin) return;
      this.#outdate(live, { src: to.href, parts: m.parts, scroll: m.scroll });
      return;
    }
    if (live.next?.frame === frame) {
      if (m.type === "ready") {
        live.next.told = m;
        this.#dress(frame);
      } else if (m.type === "drawn") this.#replace(key, frame);
      return;
    }
    switch (m.type) {
      case "ready":
        live.heard = true;
        this.#greet(key, m);
        break;
      case "drawn":
        this.#show(key);
        break;
      case "pictured":
        if (key === this.#asked?.key) this.#answered(m.id, m.picture);
        break;
      case "snapshot":
        this.#snapshots.get(m.id)?.(m.snapshot);
        break;
      case "cursor":
        this.style.setProperty("--cursor", m.cursor);
        break;
      case "typing": {
        // What a hand is on is seen at once.
        if (m.on) this.#show(key);
        this.#typing = m.on ? key : null;
        this.#nodes.get(key)?.toggleAttribute("data-typing", m.on);
        if (!m.on) this.focus({ preventScroll: true });
        else if (this.shadowRoot?.activeElement !== frame) frame.focus();
        this.#emit("typing", { key, on: m.on });
        this.#swap(key);
        break;
      }
      case "unused": {
        const k = this.#view.zoom * PAN;
        // An app in use stays where it is, but for what is out of view.
        const [dx, dy] =
          this.#mode === "edit"
            ? [m.dx * k, m.dy * k]
            : this.#toward(key, m.dx * k, m.dy * k);
        if (!dx && !dy) break;
        this.#view.x -= dx;
        this.#view.y -= dy;
        this.#draw();
        break;
      }
      // What was done by hand, for whoever writes it: see `editor.ts`.
      case "selected":
        if (m.element) this.#show(key);
        this.#emit(m.type, { ...m, key });
        break;
      case "box":
      case "resized":
      case "dropped":
      case "retyped":
      case "settled":
      case "drafted":
        this.#emit(m.type, { ...m, key });
        break;
      case "picked":
        this.#emit("pick", { key, element: m.element satisfies Element });
        break;
      case "rects":
        this.#rects.set(key, m.rects);
        this.#placePins();
        this.#emit("rects", { key, rects: m.rects });
        break;
      case "moved":
        this.#emit("moved", { key, path: m.path });
        break;
      case "tried":
        this.#emit("tried", { key, change: m.key, ok: m.ok });
        break;
      case "wheel": {
        // From the page's place to the board's.
        const page = frame.getBoundingClientRect();
        const box = this.getBoundingClientRect();
        const k = page.width / this.size[0];
        const at = {
          x: page.left + m.x * k - box.left,
          y: page.top + m.y * k - box.top,
        };
        this.zoom(nearer(m.dy, !!m.lines), at);
        break;
      }
    }
  };

  #placePins() {
    for (const pin of this.#over.querySelectorAll(".pin, .over > .work"))
      pin.remove();
    const [w, h] = this.size;
    for (const p of this.#pins) {
      const at = this.#at.get(p.tile);
      const r = this.#rects.get(p.tile)?.[p.key];
      if (!at || !r || !this.#pinned(p, p.tile)) continue;
      // Scrolled out of its screen, it is not seen.
      if (r.x > w || r.y > h || r.x + r.width < 0 || r.y + r.height < 0)
        continue;
      if (p.working) {
        const box = document.createElement("div");
        box.className = "work";
        const [x, y] = [Math.max(0, r.x), Math.max(0, r.y)];
        put(box, at.x + x, at.y + y);
        box.style.setProperty("--w", String(Math.min(w, r.x + r.width) - x));
        box.style.setProperty("--h", String(Math.min(h, r.y + r.height) - y));
        // Drawn again, it goes on where it was.
        box.style.setProperty("--since", `-${performance.now() % 3600}ms`);
        this.#over.append(box);
        continue;
      }
      const pin = document.createElement("button");
      pin.type = "button";
      pin.className = "pin";
      pin.textContent = p.label;
      pin.setAttribute("aria-label", `Note ${p.label}`);
      if (p.done) pin.dataset.done = "";
      put(pin, at.x + Math.min(w, r.x + r.width), at.y + Math.max(0, r.y));
      pin.addEventListener("click", () => this.#emit("pin", { key: p.key }));
      this.#over.append(pin);
    }
  }

  /** The screen whose page is at a point: not its title. */
  #pageAt(x: number, y: number) {
    const under = (this.shadowRoot as ShadowRoot).elementsFromPoint(x, y);
    const on = under.find((n) => n.matches(".screen, .head"));
    const tile = on?.closest<HTMLElement>(".tile");
    return tile?.dataset.key ?? null;
  }

  #tileAt(x: number, y: number) {
    const under = (this.shadowRoot as ShadowRoot).elementsFromPoint(x, y);
    const tile = under.find((n) => n.matches(".tile, .head"));
    return (tile as HTMLElement | undefined)?.dataset.key ?? null;
  }

  #listen() {
    let drag: { x: number; y: number; id: number } | null = null;
    let moved = false;
    /** The screen a press began on, while it is changed by hand. */
    let hand: { key: string; id: number; x: number; y: number } | null = null;
    let over: string | null = null;
    let next: {
      key: string;
      x: number;
      y: number;
      alt: boolean;
      loose: boolean;
    } | null = null;
    // The page hears of a move once a frame.
    const point = (e: PointerEvent, key: string) => {
      const first = !next;
      next = { key, ...this.#inPage(key, e), alt: e.altKey, loose: e.shiftKey };
      if (first)
        requestAnimationFrame(() => {
          const m = next;
          next = null;
          if (!m) return;
          const { key, ...at } = m;
          this.say({ type: "point", kind: "move", ...at }, key);
        });
    };
    /** Where a run of the wheel goes, from where it began. */
    const run = { page: false, at: 0 };
    this.addEventListener(
      "wheel",
      (e) => {
        e.preventDefault();
        const mine =
          this.#mode === "edit" && !e.ctrlKey && !e.metaKey && this.#selected;
        if (mine) {
          if (performance.now() - run.at > 200)
            run.page = this.#pageAt(e.clientX, e.clientY) === mine;
          run.at = performance.now();
          if (run.page && this.#live.get(mine)?.ready) {
            const k = (e.deltaMode ? 30 : 1) / this.#view.zoom;
            const dx = (e.shiftKey ? e.deltaY : e.deltaX) * k;
            const dy = (e.shiftKey ? 0 : e.deltaY) * k;
            this.say({ type: "scroll", ...this.#inPage(mine, e), dx, dy });
            return;
          }
        }
        const r = this.getBoundingClientRect();
        if (e.ctrlKey || e.metaKey) {
          // A pinch comes as a wheel with Ctrl.
          this.zoom(nearer(e.deltaY, !!e.deltaMode), {
            x: e.clientX - r.left,
            y: e.clientY - r.top,
          });
        } else {
          const lines = (e.deltaMode ? 30 : 1) * PAN;
          this.#view.x -= (e.shiftKey ? e.deltaY : e.deltaX) * lines;
          this.#view.y -= (e.shiftKey ? 0 : e.deltaY) * lines;
          this.#draw();
        }
      },
      { passive: false },
    );
    this.addEventListener("pointerdown", (e) => {
      if (e.button !== 0 && e.button !== 1) return;
      // A pin's click is its own.
      if ((e.composedPath()[0] as HTMLElement).matches?.(".pin")) return;
      // Middle button pans always; the left one on the board, or with space.
      const panning = e.button === 1 || this.hasAttribute("data-panning");
      if (
        !panning &&
        (this.#mode === "use" || this.#mode === "point") &&
        this.#tileAt(e.clientX, e.clientY) === this.#selected &&
        this.#selected
      )
        return;
      const key = this.#pageAt(e.clientX, e.clientY);
      if (this.#typing && key !== this.#typing)
        this.say({ type: "typed" }, this.#typing);
      if (!panning && this.#mode === "edit" && key) {
        this.#emit("press", {});
        const at = this.#inPage(key, e);
        this.selected = key;
        this.focus({ preventScroll: true });
        this.setPointerCapture(e.pointerId);
        if (this.#live.get(key)?.ready) {
          hand = { key, id: e.pointerId, x: e.clientX, y: e.clientY };
          this.#held = key;
          const add = e.shiftKey;
          this.say({ type: "point", kind: "down", ...at, add }, key);
        } else this.#pressed = { key, ...at };
        return;
      }
      drag = { x: e.clientX, y: e.clientY, id: e.pointerId };
      moved = false;
      this.setPointerCapture(e.pointerId);
    });
    this.addEventListener("pointermove", (e) => {
      if (hand?.id === e.pointerId) return point(e, hand.key);
      if (!drag && this.#mode === "edit") {
        const key = this.#pageAt(e.clientX, e.clientY);
        if (over && over !== key)
          this.say({ type: "point", kind: "leave", x: 0, y: 0 }, over);
        over = key;
        if (key) point(e, key);
      }
      if (!drag || drag.id !== e.pointerId) return;
      const dx = e.clientX - drag.x;
      const dy = e.clientY - drag.y;
      if (!moved && Math.hypot(dx, dy) < 4) return;
      moved = true;
      this.#view.x += dx;
      this.#view.y += dy;
      drag = { ...drag, x: e.clientX, y: e.clientY };
      this.#draw();
    });
    const tap = (e: MouseEvent) => {
      const r = this.getBoundingClientRect();
      this.#emit("tap", { x: e.clientX - r.left, y: e.clientY - r.top });
    };
    // The other button picks too, and the menu is the board's.
    this.addEventListener("contextmenu", (e) => {
      const key = this.#mode === "edit" && this.#pageAt(e.clientX, e.clientY);
      if (!key) return;
      e.preventDefault();
      if (!this.#live.get(key)?.ready || hand) return;
      this.#emit("press", {});
      const at = this.#inPage(key, e);
      this.selected = key;
      this.focus({ preventScroll: true });
      this.say({ type: "point", kind: "down", ...at }, key);
      this.say({ type: "point", kind: "up", ...at }, key);
      tap(e);
    });
    const release = (e: PointerEvent, kind: "up" | "cancel") => {
      if (hand?.id !== e.pointerId) return false;
      const { key, x, y } = hand;
      hand = null;
      const at = this.#inPage(key, e);
      // The last move, should its frame not have come.
      if (next && kind === "up")
        this.say(
          {
            type: "point",
            kind: "move",
            ...at,
            alt: e.altKey,
            loose: e.shiftKey,
          },
          key,
        );
      next = null;
      this.say({ type: "point", kind, ...at }, key);
      if (kind === "up" && Math.hypot(e.clientX - x, e.clientY - y) < 4) tap(e);
      this.#held = null;
      this.#swap(key);
      return true;
    };
    this.addEventListener("pointercancel", (e) => {
      release(e, "cancel");
      drag = null;
    });
    this.addEventListener("pointerleave", () => {
      if (over && !hand)
        this.say({ type: "point", kind: "leave", x: 0, y: 0 }, over);
      over = null;
    });
    this.addEventListener("pointerup", (e) => {
      if (release(e, "up")) return;
      if (!drag) return;
      drag = null;
      if (moved) return;
      this.#emit("press", {});
      // A click: on a screen selects it. The pointer is captured, so the
      // event says only the board.
      this.selected = this.#tileAt(e.clientX, e.clientY);
    });
    this.addEventListener("dblclick", (e) => {
      const on = this.#pageAt(e.clientX, e.clientY);
      if (this.#mode === "edit" && on && this.#live.get(on)?.ready) {
        const at = this.#inPage(on, e);
        this.say({ type: "point", kind: "double", ...at }, on);
        return;
      }
      const key = this.#tileAt(e.clientX, e.clientY);
      if (key) this.fit(key);
    });
    // Space held: the board moves, whatever the mode, as in drawing tools.
    const space = (down: boolean) => (e: KeyboardEvent) => {
      if (e.key !== " " || e.repeat) return;
      const typing = (e.composedPath()[0] as HTMLElement)?.closest?.(
        "input, textarea, [contenteditable]",
      );
      if (typing) return;
      if (down && !this.matches(":hover")) return;
      e.preventDefault();
      this.toggleAttribute("data-panning", down);
    };
    addEventListener("keydown", space(true));
    addEventListener("keyup", space(false));
    addEventListener("blur", () => this.removeAttribute("data-panning"));
    this.addEventListener("keydown", (e) => {
      const step = e.shiftKey ? 200 : 60;
      const keys: Record<string, () => void> = {
        ArrowLeft: () => {
          this.#view.x += step;
        },
        ArrowRight: () => {
          this.#view.x -= step;
        },
        ArrowUp: () => {
          this.#view.y += step;
        },
        ArrowDown: () => {
          this.#view.y -= step;
        },
        "+": () => this.zoom(1.25),
        "=": () => this.zoom(1.25),
        "-": () => this.zoom(0.8),
        "0": () => this.fit(),
        "1": () => {
          if (this.#selected) this.fit(this.#selected);
        },
        Escape: () => {
          this.selected = null;
        },
      };
      const act = keys[e.key];
      if (!act || e.target !== this) return;
      e.preventDefault();
      act();
      this.#draw();
    });
  }
}

if (!customElements.get("atom-canvas"))
  customElements.define("atom-canvas", AtomCanvas);

declare global {
  interface HTMLElementTagNameMap {
    "atom-canvas": AtomCanvas;
  }
}

/**
 * `<atom-canvas-comments>`: threads pinned to elements of the screens on a
 * board, for any host that keeps them: Atomic for a team, a page for one
 * person. Plain DOM, so no framework is needed; the host decides who writes,
 * where they are kept and how others hear of them.
 */

import type { AtomCanvas, Element } from "./board";

export type Comment = {
  id: string;
  /** The screen, and where on it. */
  tile: string;
  at: string | null;
  selector: string;
  author: string;
  text: string;
  /** When, in ms since 1970. */
  when: number;
  replies: { author: string; text: string; when: number }[];
  resolved: boolean;
};

/** What a host does with comments. Each returns once it is kept. */
export interface Host {
  list(): Promise<Comment[]>;
  add(
    c: Omit<Comment, "id" | "when" | "replies" | "resolved" | "author">,
  ): Promise<Comment>;
  reply(id: string, text: string): Promise<Comment>;
  resolve(id: string, resolved: boolean): Promise<Comment>;
  /** Tell when others change them; returns how to stop. */
  watch?(changed: () => void): () => void;
}

const STYLE = `
:host { position: absolute; inset: 0; pointer-events: none; font: 13px/1.4 system-ui, sans-serif; color: var(--canvas-foreground, #1d1d1b); }
.card { position: absolute; width: 300px; max-height: 60%; overflow: auto; pointer-events: auto; background: var(--canvas-card, #fff); border: 1px solid var(--canvas-line, #e4e4df); border-radius: 10px; box-shadow: 0 8px 28px #0002; padding: 12px; display: grid; gap: 8px; }
.card[hidden] { display: none; }
.card p { margin: 0; white-space: pre-wrap; }
.who { font-weight: 600; } .when { color: var(--canvas-muted, #6b6b66); font-size: 12px; margin-left: 6px; }
textarea { font: inherit; min-height: 60px; padding: 6px 8px; border: 1px solid var(--canvas-line, #e4e4df); border-radius: 6px; resize: vertical; }
.row { display: flex; gap: 6px; justify-content: flex-end; }
button { font: inherit; border: 1px solid var(--canvas-line, #e4e4df); background: transparent; border-radius: 6px; padding: 4px 10px; cursor: pointer; }
button.main { background: var(--canvas-accent, #6d5dfc); border-color: transparent; color: #fff; }
.shows { color: var(--canvas-muted, #6b6b66); font-size: 12px; }
`;

export class AtomCanvasComments extends HTMLElement {
  #board: AtomCanvas | null = null;
  #host: Host | null = null;
  #all: Comment[] = [];
  #card: HTMLElement;
  #stop: (() => void) | undefined;
  #off: (() => void)[] = [];

  constructor() {
    super();
    const root = this.attachShadow({ mode: "open" });
    const style = document.createElement("style");
    style.textContent = STYLE;
    this.#card = document.createElement("div");
    this.#card.className = "card";
    this.#card.hidden = true;
    this.#card.setAttribute("role", "dialog");
    root.append(style, this.#card);
  }

  /** The board to comment on, and who keeps the comments. */
  connect(board: AtomCanvas, host: Host) {
    this.disconnect();
    this.#board = board;
    this.#host = host;
    const on = <T>(type: string, f: (d: T) => void) => {
      const h = (e: Event) => f((e as CustomEvent<T>).detail);
      board.addEventListener(type, h);
      this.#off.push(() => board.removeEventListener(type, h));
    };
    on("pick", (d: { key: string; element: Element }) =>
      this.#compose(d.key, d.element),
    );
    on("pin", (d: { key: string }) => this.#open(d.key));
    this.#stop = host.watch?.(() => this.refresh());
    return this.refresh();
  }

  disconnect() {
    for (const off of this.#off) off();
    this.#off = [];
    this.#stop?.();
  }

  disconnectedCallback() {
    this.disconnect();
  }

  get comments() {
    return this.#all;
  }

  async refresh() {
    if (!this.#host || !this.#board) return;
    this.#all = await this.#host.list();
    this.#board.pins = this.#all.map((c, i) => ({
      key: c.id,
      tile: c.tile,
      at: c.at,
      selector: c.selector,
      label: String(i + 1),
      done: c.resolved,
    }));
  }

  #close() {
    this.#card.hidden = true;
  }

  #place() {
    const card = this.#card;
    card.hidden = false;
    card.style.right = "16px";
    card.style.top = "16px";
  }

  #compose(tile: string, e: Element) {
    const card = this.#card;
    card.replaceChildren();
    card.setAttribute("aria-label", "New comment");
    const shows = Object.assign(document.createElement("div"), {
      className: "shows",
      textContent: e.text ? `On “${e.text.slice(0, 60)}”` : `On a ${e.tag}`,
    });
    const text = Object.assign(document.createElement("textarea"), {
      placeholder: "Comment",
    });
    text.setAttribute("aria-label", "Comment");
    const send = async () => {
      if (!text.value.trim() || !this.#host) return;
      await this.#host.add({
        tile,
        at: e.at,
        selector: e.selector,
        text: text.value.trim(),
      });
      card.hidden = true;
      await this.refresh();
    };
    text.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" && (ev.metaKey || ev.ctrlKey)) send();
      if (ev.key === "Escape") card.hidden = true;
    });
    card.append(
      shows,
      text,
      this.#row([
        ["Cancel", () => this.#close()],
        ["Comment", send, true],
      ]),
    );
    this.#place();
    text.focus();
  }

  #open(id: string) {
    const c = this.#all.find((c) => c.id === id);
    if (!c) return;
    const card = this.#card;
    card.replaceChildren();
    card.setAttribute("aria-label", "Comment");
    const said = (who: string, text: string, when: number) => {
      const p = document.createElement("p");
      const name = Object.assign(document.createElement("span"), {
        className: "who",
        textContent: who,
      });
      const at = Object.assign(document.createElement("span"), {
        className: "when",
        textContent: new Date(when).toLocaleString(),
      });
      p.append(name, at, document.createElement("br"), text);
      return p;
    };
    card.append(
      said(c.author, c.text, c.when),
      ...c.replies.map((r) => said(r.author, r.text, r.when)),
    );
    const text = Object.assign(document.createElement("textarea"), {
      placeholder: "Reply",
    });
    text.setAttribute("aria-label", "Reply");
    const reply = async () => {
      if (!text.value.trim() || !this.#host) return;
      await this.#host.reply(c.id, text.value.trim());
      await this.refresh();
      this.#open(c.id);
    };
    const resolve = async () => {
      await this.#host?.resolve(c.id, !c.resolved);
      card.hidden = true;
      await this.refresh();
    };
    card.append(
      text,
      this.#row([
        [c.resolved ? "Open again" : "Resolve", resolve],
        ["Close", () => this.#close()],
        ["Reply", reply, true],
      ]),
    );
    this.#place();
  }

  #row(buttons: [string, () => unknown, boolean?][]) {
    const row = document.createElement("div");
    row.className = "row";
    for (const [label, act, main] of buttons) {
      const b = Object.assign(document.createElement("button"), {
        type: "button",
        textContent: label,
      });
      if (main) b.className = "main";
      b.addEventListener("click", () => act());
      row.append(b);
    }
    return row;
  }
}

if (!customElements.get("atom-canvas-comments"))
  customElements.define("atom-canvas-comments", AtomCanvasComments);

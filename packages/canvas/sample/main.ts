// A host of the canvas without a framework: the shape of what Atomic does
// from a LiveView hook. The screens come from the address:
// `?token=…&size=1280x800&tiles=<JSON of [key, title, src]>`, and the comments
// are kept in this browser.

import type { AtomCanvas, Mode } from "../src/board";
import "../src/board";
import type { AtomCanvasComments, Comment, Host } from "../src/comments";
import "../src/comments";

// Behind `#` too, which no server sees: a hundred screens make a long address.
const q = new URLSearchParams(location.search + "&" + location.hash.slice(1));
const board = document.querySelector("atom-canvas") as AtomCanvas;
const layer = document.querySelector(
  "atom-canvas-comments",
) as AtomCanvasComments;
const [w, h] = (q.get("size") ?? "1280x800").split("x").map(Number);
board.token = q.get("token") ?? "";
board.size = [w, h];
// How many live pages, and loading at once, for measuring.
board.capacity = Number(q.get("capacity") ?? board.capacity);
board.loading = Number(q.get("loading") ?? board.loading);
board.tiles = (
  JSON.parse(q.get("tiles") ?? "[]") as [string, string, string | null][]
).map(([key, title, src]) => ({ key, title, src }));

const KEY = "atom-canvas-sample-comments";
const read = (): Comment[] => JSON.parse(localStorage.getItem(KEY) ?? "[]");
const keep = (all: Comment[]) => localStorage.setItem(KEY, JSON.stringify(all));
const change = async (id: string, f: (c: Comment) => void) => {
  const all = read();
  const c = all.find((c) => c.id === id);
  if (!c) throw new Error("no such comment");
  f(c);
  keep(all);
  return c;
};
const host: Host = {
  list: async () => read(),
  add: async (c) => {
    const made = {
      ...c,
      id: crypto.randomUUID(),
      author: "You",
      when: Date.now(),
      replies: [],
      resolved: false,
    };
    keep([...read(), made]);
    return made;
  },
  reply: (id, text) =>
    change(id, (c) =>
      c.replies.push({ author: "You", text, when: Date.now() }),
    ),
  resolve: (id, resolved) =>
    change(id, (c) => {
      c.resolved = resolved;
    }),
  watch: (changed) => {
    const heard = (e: StorageEvent) => e.key === KEY && changed();
    addEventListener("storage", heard);
    return () => removeEventListener("storage", heard);
  },
};
layer.connect(board, host);

for (const b of document.querySelectorAll<HTMLButtonElement>("[data-mode]")) {
  b.addEventListener("click", () => {
    board.mode = b.dataset.mode as Mode;
    for (const o of document.querySelectorAll("[data-mode]"))
      o.setAttribute("aria-pressed", String(o === b));
  });
}
document
  .querySelector("[data-fit]")
  ?.addEventListener("click", () => board.fit());
board.addEventListener("zoom", (e) => {
  (document.querySelector(".zoom") as HTMLElement).textContent =
    `${Math.round((e as CustomEvent).detail.zoom * 100)}%`;
});

// `?bench=<address>`: pan and zoom by itself once the screens are live, and
// send how smooth it was there, for browsers that cannot be driven.
const bench = q.get("bench");
if (bench) {
  const frame = () => new Promise((r) => requestAnimationFrame(r));
  const live = () => board.shadowRoot?.querySelectorAll("iframe").length ?? 0;
  (async () => {
    for (let i = 0; i < 600 && live() < Math.min(6, board.tiles.length); i++)
      await frame();
    // Time for the pages to settle, before anything moves.
    await new Promise((r) => setTimeout(r, Number(q.get("settle") ?? 3000)));
    const box = board.getBoundingClientRect();
    const wheel = (dx: number, dy: number, ctrlKey = false) =>
      board.dispatchEvent(
        new WheelEvent("wheel", {
          deltaX: dx,
          deltaY: dy,
          ctrlKey,
          clientX: box.left + box.width / 2,
          clientY: box.top + box.height / 2,
          bubbles: true,
          cancelable: true,
        }),
      );
    const run = async (n: number, f: (i: number) => void) => {
      board.smooth();
      for (let i = 0; i < n; i++) {
        f(i);
        await frame();
      }
      return board.smooth();
    };
    const pan = await run(240, (i) =>
      wheel(i % 60 < 30 ? 30 : -30, i % 40 < 20 ? 12 : -12),
    );
    const zoom = await run(120, (i) => wheel(0, i % 60 < 30 ? -20 : 20, true));
    // Then close enough for screens to be live, across many of them.
    board.fit();
    await new Promise((r) => setTimeout(r, 400));
    board.zoomTo(0.3);
    await new Promise((r) => setTimeout(r, 2000));
    const across = await run(300, (i) =>
      wheel(i < 150 ? 60 : -60, i % 100 < 50 ? 20 : -20),
    );
    const most = live();
    await fetch(bench, {
      method: "POST",
      mode: "no-cors",
      body: JSON.stringify({
        agent: navigator.userAgent,
        tiles: board.tiles.length,
        live: most,
        across,
        pan,
        zoom,
      }),
    });
  })();
}

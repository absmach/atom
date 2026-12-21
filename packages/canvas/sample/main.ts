// A host of the canvas without a framework: the shape of what Atomic does
// from a LiveView hook. The screens come from the address:
// `?token=…&size=1280x800&tiles=<JSON of [key, title, src]>`, and the comments
// are kept in this browser.

import type { AtomCanvas, Mode } from "../src/board";
import "../src/board";
import type { AtomCanvasComments, Comment, Host } from "../src/comments";
import "../src/comments";

const q = new URLSearchParams(location.search);
const board = document.querySelector("atom-canvas") as AtomCanvas;
const layer = document.querySelector(
  "atom-canvas-comments",
) as AtomCanvasComments;
const [w, h] = (q.get("size") ?? "1280x800").split("x").map(Number);
board.token = q.get("token") ?? "";
board.size = [w, h];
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

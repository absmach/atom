// The canvas on an app that is no React, no Vite and no JSX: pages that a
// server draws from what it keeps, each element with a name of the server's
// own in `data-key`. The server is asked for what a person wants and changes
// what it keeps, as a server of templates with drafts would. Nothing here is
// known to the canvas but `Source` and the page's `attributes`.
//
//   node e2e/templates.mjs [browser's path]

import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import http from "node:http";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { listen, read, sample, TOKEN } from "./serve.mjs";

const here = dirname(fileURLToPath(import.meta.url));

let kept = [
  { key: "title", text: "Orders", style: {} },
  { key: "note", text: "Nothing is late", style: {} },
  { key: "help", text: "Ask us", style: {} },
];
const past = [];
const future = [];
const pages = new Set();
const css = (style) =>
  Object.entries(style)
    .map(
      ([k, v]) => `${k.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)}:${v}`,
    )
    .join(";");
const body = () =>
  kept
    .map((e) => `<p data-key="${e.key}" style="${css(e.style)}">${e.text}</p>`)
    .join("");
const became = (next) => {
  kept = next;
  for (const res of pages) res.write(`data: ${JSON.stringify(body())}\n\n`);
  return { file: "the draft", undoable: past.length, redoable: future.length };
};
const step = (from, to) => {
  to.push(kept);
  return became(from.pop());
};

/** What a person wants, done to what is kept. */
function edit([key], intent) {
  const i = kept.findIndex((e) => e.key === key);
  if (intent.kind === "remove" && kept.length < 3)
    return { refused: "a page has two parts at least" };
  const next = structuredClone(kept);
  if (intent.kind === "words") next[i].text = intent.text;
  else if (intent.kind === "look") Object.assign(next[i].style, intent.look);
  else if (intent.kind === "remove") next.splice(i, 1);
  else if (intent.kind === "move") {
    const [it] = next.splice(i, 1);
    const to = next.findIndex((e) => e.key === intent.to[0].at);
    next.splice(intent.where === "before" ? to : to + 1, 0, it);
  } else return { refused: "the server does not do that yet" };
  past.push(kept);
  future.length = 0;
  return { ...became(next), at: intent.kind === "remove" ? null : key };
}

const server = http.createServer(async (req, res) => {
  res.setHeader("access-control-allow-origin", "*");
  const half = /^\/canvas\/(\w+\.js)$/.exec(req.url);
  if (half) {
    res.setHeader("content-type", "text/javascript");
    res.end(readFileSync(join(here, "../src/page", half[1])));
  } else if (req.url === "/live") {
    res.setHeader("content-type", "text/event-stream");
    res.write("\n");
    pages.add(res);
  } else if (req.method === "POST") {
    const asked = JSON.parse(await read(req));
    const out = {
      "/edit": () => edit(asked.places, asked.intent),
      "/undo": () => step(past, future),
      "/redo": () => step(future, past),
    }[req.url]();
    res.end(JSON.stringify(out));
  } else {
    res.setHeader("content-type", "text/html");
    res.end(`<!doctype html><head>
<script type="module" data-atom-canvas data-token="${TOKEN}">
import { attributes, start } from "/canvas/core.js";
start(document.querySelector("[data-atom-canvas]"), { origins: attributes("data-key") });
</script>
<style>body { font: 16px system-ui; margin: 40px; } p { width: 400px; padding: 8px; }</style>
</head><body><main>${body()}</main><script>
new EventSource("/live").onmessage = (e) => { document.querySelector("main").innerHTML = JSON.parse(e.data); };
</script></body>`);
  }
});
const at = `http://127.0.0.1:${await listen(server)}`;
const cache = mkdtempSync(join(here, ".templates-"));
const board = await sample(cache);
const [, , executablePath] = process.argv;
const browser = await chromium.launch({ executablePath });
let failed = false;
try {
  const page = await browser.newPage({
    viewport: { width: 1400, height: 900 },
  });
  page.setDefaultTimeout(8000);
  const q = new URLSearchParams({
    token: TOKEN,
    size: "1000x700",
    tiles: JSON.stringify([["home", "Home", `${at}/`]]),
  });
  await page.goto(`http://127.0.0.1:${board.httpServer.address().port}/?${q}`);
  const app = page.frameLocator('iframe[title="Home"]');
  await app.locator("p").first().waitFor();
  await page.evaluate((at) => {
    const { board, Editor } = globalThis;
    const ask = async (path, body = {}) =>
      (
        await fetch(at + path, { method: "POST", body: JSON.stringify(body) })
      ).json();
    const all = "words look classes duplicate remove group after inside";
    globalThis.editor = new Editor(board, {
      learn: async () => ({
        can: Object.fromEntries(all.split(" ").map((k) => [k, null])),
        excerpt: null,
      }),
      edit: async ([{ target, intent }]) => {
        const out = await ask("/edit", {
          places: target.marks.map((m) => m.at),
          intent,
        });
        // Its names stay: no place moves when another changes.
        return out.refused ? out : { ...out, tried: true, forward: (m) => m };
      },
      left: () => true,
      copy: async () => ({ refused: "not here" }),
      undo: () => ask("/undo"),
      redo: () => ask("/redo"),
    });
    board.mode = "edit";
    board.look({ x: 0, y: 0, zoom: 1 });
  }, at);
  await page.waitForTimeout(300);
  const mid = async (key, dy = 0.5) => {
    const b = await app.locator(`[data-key=${key}]`).boundingBox();
    return [b.x + b.width / 2, b.y + b.height * dy];
  };
  const idle = async () => {
    await page.waitForTimeout(80);
    await page.evaluate(() => globalThis.editor.idle());
  };
  const state = () => page.evaluate(() => globalThis.editor.state);
  const first = structuredClone(kept);

  await page.mouse.dblclick(...(await mid("note")));
  await page.waitForFunction(() => globalThis.editor.state.typing);
  await page.keyboard.type("Two are late");
  await page.keyboard.press("Enter");
  await idle();
  assert.equal(kept[1].text, "Two are late");
  await app.locator("p", { hasText: "Two are late" }).waitFor();
  console.log("ok   words, on a page the server drew");

  const [x, y] = await mid("help");
  await page.mouse.click(x, y);
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x, y - 30, { steps: 3 });
  await page.mouse.move(...(await mid("title", 0.1)), { steps: 3 });
  await page.waitForTimeout(50);
  await page.mouse.up();
  await idle();
  assert.deepEqual(
    kept.map((e) => e.key),
    ["help", "title", "note"],
  );
  assert.equal((await state()).element.words, "Ask us");
  await page.evaluate(() => globalThis.editor.look({ padding: "24px" }));
  await idle();
  assert.equal(kept[0].style.padding, "24px");
  console.log("ok   another place, then a look, on the one that is picked");

  await page.keyboard.press("Delete");
  await idle();
  await page.mouse.click(...(await mid("note")));
  await page.waitForFunction(() => globalThis.editor.state.element);
  await page.keyboard.press("Delete");
  await idle();
  assert.equal((await state()).refused.why, "a page has two parts at least");
  console.log("ok   what the server refuses, in its words");

  while ((await state()).undoable) {
    await page.evaluate(() => globalThis.editor.undo());
    await idle();
  }
  assert.deepEqual(kept, first);
  console.log("ok   undone");
} catch (e) {
  failed = true;
  console.log("FAIL", e.stack);
}
await browser.close();
await board.close();
rmSync(cache, { recursive: true, force: true });
process.exit(failed ? 1 : 0);

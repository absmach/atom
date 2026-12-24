// A screen is never blank between its picture and its page: not as the board
// opens, nor as it zooms or moves, though pages take a while to draw. All that
// a person could see is recorded, and what is white in it is counted: neither
// the board, the pictures nor the pages here have any.
//
//   node e2e/flash.mjs [browser's path]

import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import http from "node:http";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { listen, sample, TOKEN } from "./serve.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const colour = "#2a6f97";
const picture = `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="700"><rect width="1000" height="700" fill="${colour}"/></svg>`)}`;

const server = http.createServer((req, res) => {
  const half = /^\/canvas\/(\w+\.js)$/.exec(req.url);
  if (half) {
    res.setHeader("content-type", "text/javascript");
    res.end(readFileSync(join(here, "../src/page", half[1])));
    return;
  }
  res.setHeader("content-type", "text/html");
  // Loaded, and not drawn yet, as an app that asks for its data first.
  res.end(`<!doctype html><head>
<script type="module" data-atom-canvas data-token="${TOKEN}">
import { start } from "/canvas/core.js";
start(document.querySelector("[data-atom-canvas]"));
setTimeout(() => {
  document.body.innerHTML = '<main data-at="a" style="position:fixed;inset:0;background:${colour}">Drawn</main>';
}, 250);
</script></head><body></body>`);
});
const at = `http://127.0.0.1:${await listen(server)}`;
const cache = mkdtempSync(join(here, ".flash-"));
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
    tiles: "[]",
  });
  await page.goto(`http://127.0.0.1:${board.httpServer.address().port}/?${q}`);
  await page.addStyleTag({
    content:
      "body { visibility: hidden; background: #444 } atom-canvas { visibility: visible; --canvas-background: #444; --canvas-card: #444; --canvas-foreground: #999; }",
  });

  const cdp = await page.context().newCDPSession(page);
  const eyes = await browser.newPage();
  let seen = [];
  cdp.on("Page.screencastFrame", ({ data, sessionId }) => {
    seen.push(data);
    cdp.send("Page.screencastFrameAck", { sessionId }).catch(() => {});
  });
  /** How many frames showed something white while `act` ran, and after. */
  const watch = async (name, act, after = 1500) => {
    seen = [];
    await cdp.send("Page.startScreencast", { format: "png" });
    await act();
    await page.waitForTimeout(after);
    await cdp.send("Page.stopScreencast");
    const white = await eyes.evaluate(async (all) => {
      const out = [];
      for (const data of all) {
        const blob = await (
          await fetch(`data:image/png;base64,${data}`)
        ).blob();
        const image = await createImageBitmap(blob);
        const c = new OffscreenCanvas(140, 90).getContext("2d");
        c.imageSmoothingEnabled = false;
        c.drawImage(image, 0, 0, 140, 90);
        const d = c.getImageData(0, 0, 140, 90).data;
        let n = 0;
        for (let i = 0; i < d.length; i += 4)
          if (d[i] > 235 && d[i + 1] > 235 && d[i + 2] > 235) n++;
        out.push(n);
      }
      return out;
    }, seen);
    const bad = white.filter((n) => n > 20).length;
    console.log(
      `${bad ? "FAIL" : "ok  "} ${name}: ${bad} of ${white.length} frames`,
    );
    if (bad) failed = true;
  };
  const live = () =>
    page.evaluate(
      () => globalThis.board.shadowRoot.querySelectorAll("iframe").length,
    );
  const zoom = async (by, times) => {
    for (let i = 0; i < times; i++) {
      await page.evaluate((by) => globalThis.board.zoom(by), by);
      await page.waitForTimeout(16);
    }
  };

  await watch("opened", () =>
    page.evaluate(
      ([at, picture]) => {
        const { board } = globalThis;
        board.tiles = Array.from({ length: 20 }, (_, i) => ({
          key: `s${i}`,
          title: `Screen ${i}`,
          src: `${at}/s${i}`,
          picture,
        }));
        board.fit();
      },
      [at, picture],
    ),
  );
  await page.evaluate(() =>
    globalThis.board.look({ x: 100, y: 100, zoom: 0.12 }),
  );
  await page.waitForTimeout(600);
  await watch("zoomed in, from pictures to pages", () => zoom(1.1, 16));
  assert(await live(), "no page is live");
  await watch("zoomed in past its size", () => zoom(1.1, 12));
  await watch("zoomed out again", () => zoom(0.9, 24));
  // Titles keep their size meanwhile, and do not jump to it at the end.
  const high = await page.evaluate(async () => {
    const title = globalThis.board.shadowRoot.querySelector(".head");
    const all = [];
    for (let i = 0; i < 24; i++) {
      globalThis.board.zoom(1.1);
      await new Promise((r) => requestAnimationFrame(() => setTimeout(r)));
      all.push(title.getBoundingClientRect().height);
    }
    return all;
  });
  assert(Math.max(...high) < 36, `a title was ${Math.max(...high)}px high`);
  console.log("ok   titles keep their size as it zooms");
  await watch("moved over the others", async () => {
    await page.mouse.move(700, 450);
    for (let i = 0; i < 40; i++) {
      await page.mouse.wheel(i < 20 ? 60 : -60, i < 20 ? 40 : -40);
      await page.waitForTimeout(16);
    }
  });
} catch (e) {
  failed = true;
  console.log("FAIL", e.stack);
}
await browser.close();
await board.close();
server.closeAllConnections();
server.close();
rmSync(cache, { recursive: true, force: true });
process.exit(failed ? 1 : 0);

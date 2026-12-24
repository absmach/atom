// The canvas on a finished build, for a host that keeps drafts and writes them
// later: React built once, its elements marked by the build, and a server that
// keeps the list for every window. Nothing is written until the end, and then
// with `jsx/edit.js`, as such a host would.
//
//   node e2e/drafts.mjs [browser's path]

import assert from "node:assert/strict";
import { cpSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import http from "node:http";
import { dirname, extname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { parse } from "@babel/parser";
import react from "@vitejs/plugin-react";
import { chromium } from "playwright-core";
import { build } from "vite";
import { change, remap, shape } from "../src/jsx/edit.js";
import { PIECES } from "../src/jsx/pieces.js";
import { listen, read, sample, TOKEN } from "./serve.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = mkdtempSync(join(here, ".drafts-"));
cpSync(join(here, "plain"), root, { recursive: true });

/** Where each element is written, as an attribute before its own props. */
const marks = {
  name: "marks",
  enforce: "pre",
  transform(code, id) {
    if (!id.endsWith(".tsx")) return;
    const found = [];
    const walk = (n) => {
      if (!n || typeof n !== "object") return;
      if (n.type === "JSXOpeningElement") found.push(n);
      for (const k in n) if (k !== "loc") walk(n[k]);
    };
    walk(
      parse(code, { sourceType: "module", plugins: ["jsx", "typescript"] })
        .program,
    );
    for (const n of found.sort((a, b) => b.start - a.start)) {
      const { line, column } = n.loc.start;
      const at = `${relative(root, id)}:${line}:${column}`;
      const end = (n.typeArguments ?? n.name).end;
      code = `${code.slice(0, end)} data-source="${at}"${code.slice(end)}`;
    }
    return code;
  },
};
await build({
  root,
  configFile: false,
  logLevel: "error",
  plugins: [marks, react()],
});

let list = [];
let next = 1;
const past = [];
const future = [];
const windows = new Set();
const became = (to) => {
  list = to;
  for (const res of windows) res.write(`data: ${JSON.stringify(list)}\n\n`);
  return {
    file: "the draft",
    undoable: past.length,
    redoable: future.length,
    drafts: list,
  };
};
const step = (from, to) => {
  to.push(list);
  return became(from.pop());
};
const drafted = (intent) =>
  intent.kind === "move"
    ? { kind: "move", to: intent.to[0].at, where: intent.where }
    : intent.kind === "insert"
      ? { ...intent, ...PIECES[intent.piece] }
      : intent;

const TYPES = { ".js": "text/javascript", ".css": "text/css" };
const server = http.createServer(async (req, res) => {
  res.setHeader("access-control-allow-origin", "*");
  const half = /^\/canvas\/(\w+\.js)$/.exec(req.url);
  if (half) {
    res.setHeader("content-type", "text/javascript");
    res.end(readFileSync(join(here, "../src/page", half[1])));
  } else if (req.url === "/live") {
    res.setHeader("content-type", "text/event-stream");
    res.write(`data: ${JSON.stringify(list)}\n\n`);
    windows.add(res);
  } else if (req.method === "POST") {
    const changes = JSON.parse(await read(req));
    const out = {
      "/edit": () => {
        past.push(list);
        future.length = 0;
        const made = changes.map(({ at, intent }) => {
          const change = drafted(intent);
          return { id: String(next++), at, change };
        });
        const [{ id, at, change }] = made;
        const added = ["duplicate", "group", "insert", "paste"].includes(
          change.kind,
        );
        return {
          ...became([...list, ...made]),
          at: added ? `#${id}` : change.kind === "remove" ? null : at,
        };
      },
      "/undo": () => step(past, future),
      "/redo": () => step(future, past),
    }[req.url]();
    res.end(JSON.stringify(out));
  } else if (extname(req.url)) {
    res.setHeader("content-type", TYPES[extname(req.url)] ?? "text/plain");
    res.end(readFileSync(join(root, "dist", req.url)));
  } else {
    res.setHeader("content-type", "text/html");
    const html = readFileSync(join(root, "dist/index.html"), "utf8");
    res.end(
      (req.url === "/away"
        ? `<html><head></head><body>${AWAY}</body></html>`
        : html
      ).replace(
        "<head>",
        `<head><script type="module" data-atom-canvas data-token="${TOKEN}">
import { attributes, start } from "/canvas/core.js";
import { drafts } from "/canvas/drafts.js";
start(document.querySelector("[data-atom-canvas]"), { origins: attributes("data-source"), drafts });
</script>`,
      ),
    );
  }
});
const at = `http://127.0.0.1:${await listen(server)}`;
/** A page of the same build that has what no other has. */
const AWAY = `<main><section data-source="src/Away.tsx:3:4"><h2 data-source="src/Away.tsx:4:6">Of another page</h2><p data-source="src/Away.tsx:5:6">With a line</p></section></main>`;
const board = await sample(join(root, ".vite-board"));
const [, , executablePath] = process.argv;
const browser = await chromium.launch({ executablePath });
const errors = [];

/** A window of someone who works on the board. */
async function open() {
  const page = await browser.newPage({
    viewport: { width: 1600, height: 1000 },
  });
  page.setDefaultTimeout(8000);
  page.on("pageerror", (e) => errors.push(e.message));
  const q = new URLSearchParams({
    token: TOKEN,
    size: "1000x700",
    tiles: JSON.stringify([
      ["home", "Home", `${at}/`],
      ["other", "Other", `${at}/`],
      ["away", "Away", `${at}/away`],
    ]),
  });
  const load = async () => {
    await page.goto(
      `http://127.0.0.1:${board.httpServer.address().port}/?${q}`,
    );
    await page.frameLocator('iframe[title="Home"]').locator("main").waitFor();
    await page.evaluate((at) => {
      const { board, Editor } = globalThis;
      const ask = async (path, body = {}) =>
        (
          await fetch(at + path, { method: "POST", body: JSON.stringify(body) })
        ).json();
      let copied = null;
      const all = "words look classes duplicate remove group after inside";
      globalThis.editor = new Editor(board, {
        learn: async () => ({
          can: Object.fromEntries(all.split(" ").map((k) => [k, null])),
          excerpt: null,
        }),
        edit: async (changes) => ({
          ...(await ask(
            "/edit",
            changes.map(({ target, intent }) => ({
              at: target.marks[0].at,
              intent:
                intent.kind === "paste" ? { ...intent, ...copied } : intent,
            })),
          )),
          tried: true,
          forward: (m) => m,
        }),
        left: () => true,
        copy: async ({ tile, marks: [{ at: of }] }) => {
          const snapshot = await board.snapshot(of, tile);
          copied = { of, root: of, snapshot };
          return snapshot ? { text: of } : { refused: "it did not say" };
        },
        undo: () => ask("/undo"),
        redo: () => ask("/redo"),
      });
      new EventSource(`${at}/live`).onmessage = (e) => {
        board.drafts = JSON.parse(e.data);
      };
      board.mode = "edit";
      board.look({ x: 0, y: 40, zoom: 0.75 });
    }, at);
    await page.waitForTimeout(400);
  };
  await load();
  const frame = (title) => page.frameLocator(`iframe[title="${title}"]`);
  const t = {
    page,
    load,
    home: frame("Home"),
    other: frame("Other"),
    html: () =>
      t.home
        .locator("#root")
        .evaluate((e) => e.innerHTML.replace(/<!--.*?-->/g, "")),
    mid: async (sel, dy = 0.5) => {
      const b = await t.home.locator(sel).first().boundingBox();
      return [b.x + b.width / 2, b.y + b.height * dy];
    },
    pick: async (sel) => {
      const at = await t.home.locator(sel).first().getAttribute("data-source");
      await page.mouse.click(...(await t.mid(sel)));
      // Another one may be picked until then.
      await page.waitForFunction(
        (at) => globalThis.editor.state.element?.at === at,
        at,
      );
      await t.idle();
    },
    idle: async () => {
      await page.waitForTimeout(80);
      await page.evaluate(() => globalThis.editor.idle());
    },
    run: async (name, ...with_) => {
      await page.evaluate(
        ([name, with_]) => globalThis.editor[name](...with_),
        [name, with_],
      );
      await t.idle();
    },
  };
  return t;
}

let failed = false;
try {
  const a = await open();
  const first = await a.html();

  await a.page.mouse.dblclick(...(await a.mid("#first")));
  await a.page.waitForFunction(() => globalThis.editor.state.typing);
  await a.page.keyboard.type("Other words");
  await a.page.keyboard.press("Enter");
  await a.idle();
  assert.equal(await a.home.locator("#first").textContent(), "Other words");
  assert.equal(await a.other.locator("#first").textContent(), "Other words");
  console.log("ok   words, on every screen that has them");

  await a.pick("#card");
  await a.run("look", { padding: "40px" });
  const [x, y] = await a.mid("#card");
  await a.page.mouse.move(x, y);
  await a.page.mouse.down();
  await a.page.mouse.move(x, y - 20, { steps: 3 });
  await a.page.mouse.move(...(await a.mid("#first", 0.1)), { steps: 4 });
  await a.page.waitForTimeout(50);
  await a.page.mouse.up();
  await a.idle();
  const order = (t) =>
    t.home
      .locator("main > :not(header)")
      .evaluateAll((all) => all.map((e) => e.id || e.tagName));
  assert.deepEqual((await order(a)).slice(0, 2), ["card", "first"]);
  console.log("ok   a look, then another place");

  const had = list.length;
  await a.pick("#first");
  await a.page.mouse.move(...(await a.mid("#first")));
  await a.page.mouse.down();
  await a.page.mouse.move(...(await a.mid("#card", 0.5)), { steps: 4 });
  await a.page.mouse.move(...(await a.mid("#card", 0.9)), { steps: 4 });
  await a.page.waitForTimeout(50);
  await a.page.mouse.up();
  await a.idle();
  assert.equal(list.length, had);
  console.log("ok   put back where it was, no draft");

  await a.pick("#second");
  await a.page.keyboard.press("Delete");
  await a.idle();
  assert.equal(await a.home.locator("#second").isVisible(), false);
  const done = await a.html();
  console.log("ok   taken away");

  const b = await open();
  assert.equal(await b.html(), done);
  await a.load();
  assert.equal(await a.html(), done);
  console.log("ok   the same in another window, and loaded again");

  await b.pick("#card");
  await b.run("look", { color: "red" });
  await a.page.waitForFunction(
    () => globalThis.board.drafts.at(-1)?.change.look?.color === "red",
  );
  await a.page.waitForTimeout(100);
  assert.equal(await a.html(), await b.html());
  await b.run("undo");
  await a.page.waitForTimeout(100);
  assert.equal(await a.html(), done);
  console.log("ok   what another window does, and undoes");

  // The app's own button has React draw the page again.
  await a.page.evaluate(() => {
    globalThis.board.selected = "home";
    globalThis.board.mode = "use";
  });
  await a.home.locator("button").click();
  await a.home.getByText("Pressed 1").waitFor();
  assert.deepEqual((await order(a)).slice(0, 2), ["card", "first"]);
  await a.page.evaluate(() => {
    globalThis.board.mode = "edit";
  });
  console.log("ok   there still when the app draws again");

  for (const [name, ...with_] of [
    ["duplicate"],
    ["group"],
    ["insert", "text", "after"],
  ]) {
    await b.pick("#count");
    const was = await b.html();
    await b.run(name, ...with_);
    assert.notEqual(await b.html(), was, name);
    await b.run("undo");
    assert.equal(await b.html(), was, name);
  }
  console.log("ok   copied, boxed and added, and each undone");

  // A copy, and then a part of it alone: also where the page is loaded again.
  await b.pick("header");
  await b.run("duplicate");
  const copy = b.home.locator('[data-source^="#"] h1');
  const was = await copy.textContent();
  await b.page.mouse.click(
    ...(await copy.boundingBox().then((r) => [r.x + 8, r.y + r.height / 2])),
  );
  // The copy was picked until then, at `#id`; its part is at `#id/`.
  await b.page.waitForFunction(() =>
    /^#\d+\//.test(globalThis.editor.state.element?.at),
  );
  await b.run("words", "Of the copy");
  assert.equal(await copy.textContent(), "Of the copy");
  assert.equal(await b.home.locator("h1").first().textContent(), was);
  await b.load();
  assert.equal(await copy.textContent(), "Of the copy");
  await b.run("undo");
  await b.run("undo");
  assert.equal(await b.html(), done);
  console.log("ok   a part of a copy, and not of the original");

  // One that only another page has, with what was done to it there.
  const away = b.page.frameLocator('iframe[title="Away"]');
  await b.page.evaluate(() => globalThis.board.fit("away"));
  await away.locator("section").waitFor();
  await b.page.waitForTimeout(500);
  const press = async (sel) => {
    const box = await away.locator(sel).boundingBox();
    await b.page.mouse.click(box.x + 4, box.y + box.height / 2);
    await b.page.waitForFunction(() =>
      globalThis.editor.state.element?.at.startsWith("src/Away.tsx"),
    );
    await b.idle();
  };
  await press("h2");
  await b.run("words", "Changed there");
  await b.run("goto", "parent");
  await b.page.waitForFunction(
    () => globalThis.editor.state.element?.tag === "section",
  );
  await b.run("copy");
  await b.page.evaluate(() =>
    globalThis.board.look({ x: 0, y: 40, zoom: 0.75 }),
  );
  await b.page.waitForTimeout(400);
  await b.pick("#count");
  await b.run("paste");
  const pasted = b.home.locator('section[data-source^="#"]');
  assert.equal(await pasted.innerText(), "Changed there\n\nWith a line");
  // On the other window too, with its places.
  const html = (t) =>
    t.home.locator('section[data-source^="#"]').evaluate((e) => e.outerHTML);
  assert.equal(await html(a), await html(b));
  for (let i = 0; i < 2; i++) await b.run("undo");
  assert.equal(await b.html(), done);
  console.log("ok   what is on another page is pasted as it is there by now");

  // All of them in the source, in their order, each at its place by then.
  const file = "src/App.tsx";
  let text = readFileSync(join(root, file), "utf8");
  const edits = [];
  const now = (at) => {
    for (const [was, made] of edits) at = remap(was, made, at);
    return at;
  };
  for (const d of list) {
    const c = d.change;
    const out =
      c.kind === "words"
        ? change(text, now(d.at), { text: c.text, was: c.was })
        : c.kind === "look"
          ? change(text, now(d.at), { style: c.look })
          : shape(text, now(d.at), c.to ? { ...c, to: now(c.to) } : c);
    assert(!("refused" in out), out.refused);
    edits.push([text, out.edits]);
    text = out.text;
  }
  assert.match(text, /<section[^>]*padding: 40 [\s\S]*Other words/);
  assert.doesNotMatch(text, /Second words/);
  console.log("ok   written in the source at the end");

  while (await b.page.evaluate(() => globalThis.editor.state.undoable))
    await b.run("undo");
  await b.load();
  assert.equal(await b.html(), first);
  assert.deepEqual(errors, []);
  console.log("ok   all undone, with no error in a page");
} catch (e) {
  failed = true;
  console.log("FAIL", e.stack, errors);
}
await browser.close();
await board.close();
server.closeAllConnections();
server.close();
rmSync(root, { recursive: true, force: true });
process.exit(failed ? 1 : 0);

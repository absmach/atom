// An app changed by hand on the board, in a browser: what is done on the page
// is what is written in its files, and undone byte for byte.
//
//   node e2e/edit.mjs [browser's path] [--only plain|tailwind]
//     [--test <a part of its name>] [--show <folder for pictures>]
//     [--later yes: changes wait, and are written before each look at a file]

import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromium } from "playwright-core";
import { versionOf } from "../src/jsx/edit.js";
import { serve } from "./serve.mjs";

const args = process.argv.slice(2);
/** What comes after `--name`, taken out of the arguments. */
const option = (name) => {
  const i = args.indexOf(`--${name}`);
  return i < 0 ? null : args.splice(i, 2)[1];
};
const show = option("show");
const only = option("only");
const named = option("test");
const later = option("later");
const [executablePath] = args;
const browser = await chromium.launch({ executablePath });
let failed = 0;

/** Tests on one app, each from its files as they came. */
async function on(app, tests) {
  if (only && only !== app) return;
  const s = await serve(app, later && 600_000);
  const page = await browser.newPage({
    viewport: { width: 1600, height: 1000 },
  });
  const errors = [];
  page.setDefaultTimeout(8000);
  page.on("pageerror", (e) => errors.push(e.message));
  try {
    await page.goto(s.url);
    const src = (name) => readFileSync(join(s.root, "src", name), "utf8");
    const first = {
      app: src("App.tsx"),
      kit: app === "plain" ? src("kit.tsx") : "",
    };
    const home = page.frameLocator('iframe[title="Home"]');
    await home.locator("main").waitFor({ timeout: 60000 });
    const at = async (sel, x = 0.5, y = 0.5) => {
      const b = await home.locator(sel).first().boundingBox();
      assert(b, `${sel} is on the page`);
      return [b.x + b.width * x, b.y + b.height * y];
    };
    const t = {
      page,
      home,
      root: s.root,
      writes: s.writes,
      src,
      first,
      at,
      state: () => page.evaluate(() => globalThis.editor.state),
      /** All that was asked for is done, and written. */
      idle: () =>
        page.evaluate(async () => {
          await globalThis.editor.idle();
          await globalThis.editor.save();
        }),
      drawn: () => page.evaluate(() => globalThis.editor.idle()),
      zoom: async (z) => {
        await page.evaluate((z) => {
          const b = document.querySelector("atom-canvas");
          b.look({ x: 40, y: 60, zoom: z });
          b.zoom(1.0001);
        }, z);
        await page.waitForTimeout(300);
      },
      pick: async (sel, x, y) => {
        // Nothing picked first: what is known after is of this one.
        await t.drawn();
        await page.evaluate(() => globalThis.editor.goto("none"));
        await page.waitForFunction(() => !globalThis.editor.state.element);
        await page.mouse.click(...(await at(sel, x, y)));
        await page.waitForFunction(() => globalThis.editor.state.can);
      },
      drag: async (...how) => {
        await t.carry(...how);
        await t.idle();
      },
      /** The same, and what it did may wait. */
      carry: async (from, to, keys) => {
        await page.mouse.move(...from);
        await page.mouse.down();
        for (const k of keys?.split("+") ?? []) await page.keyboard.down(k);
        await page.mouse.move((from[0] + to[0]) / 2, (from[1] + to[1]) / 2);
        await page.waitForTimeout(40);
        await page.mouse.move(...to);
        await page.waitForTimeout(40);
        await page.mouse.up();
        for (const k of keys?.split("+") ?? []) await page.keyboard.up(k);
        await page.waitForTimeout(60);
        await t.drawn();
      },
      undoAll: async () => {
        for (let i = 0; i < 30 && (await t.state()).undoable; i++) {
          await page.evaluate(() => globalThis.editor.undo());
          await t.idle();
        }
        assert.equal(src("App.tsx"), first.app);
        if (first.kit) assert.equal(src("kit.tsx"), first.kit);
      },
    };
    await t.zoom(1);
    for (const [name, test] of tests) {
      if (named && !name.includes(named)) continue;
      try {
        await test(t);
        await t.undoAll();
        console.log(`ok   ${app}: ${name}`);
      } catch (e) {
        failed++;
        console.log(
          `FAIL ${app}: ${name}\n${e.stack}\n`,
          JSON.stringify({
            ...(await t.state()),
            element: undefined,
            colours: undefined,
          }),
        );
        if (show)
          await page.screenshot({ path: join(show, `${app}-${failed}.png`) });
        await t.undoAll().catch(() => {});
      }
    }
    if (errors.length) {
      failed++;
      console.log(`FAIL ${app}: the board threw`, errors);
    }
  } finally {
    await page.close();
    await s.close();
  }
}

/** A file that also exports a function that is no component: Vite cannot put a
 * change to it in the page, which it loads again. Nobody is to see that. */
const reloads = async (t) => {
  const more = `${t.first.app}\nexport const wide = () => 3;\n`;
  const file = join(t.root, "src/App.tsx");
  const top = () =>
    t.page.evaluate(() => {
      const root = document.querySelector("atom-canvas").shadowRoot;
      const all = root.querySelectorAll('iframe[title="Home"]');
      globalThis.shown ??= [];
      const last = all[all.length - 1];
      if (globalThis.shown.at(-1)?.frame !== last)
        globalThis.shown.push({ frame: last, at: Date.now() });
      return globalThis.shown.map((s) => s.at);
    });
  const swapped = async (n) => {
    for (let i = 0; i < 400 && (await top()).length < n; i++)
      await t.page.waitForTimeout(10);
    const all = await top();
    assert(all.length >= n, "another page takes its place");
    return all.at(-1);
  };
  await t.page.addInitScript(() => {
    if (window === window.top) return;
    window.seen = [];
    const look = () => {
      const text = document.getElementById("root")?.innerText ?? "";
      if (window.seen.at(-1)?.text !== text)
        window.seen.push({ text, at: Date.now() });
      if (!window.seen.over) requestAnimationFrame(look);
    };
    look();
  });
  await top();
  try {
    writeFileSync(file, more);
    await swapped(2);
    await t.home.locator("#first").waitFor();
    await t.pick("#first");
    await t.page.evaluate(() => globalThis.editor.words("Else", "First words"));
    await t.idle();
    const at = await swapped(3);
    await t.page.waitForTimeout(300);
    const seen = await t.home.locator("#root").evaluate(() => window.seen);
    const from = seen.findLastIndex((s) => s.at <= at);
    for (const s of seen.slice(Math.max(0, from)))
      assert(s.text.includes("Else"), `it showed ${JSON.stringify(s.text)}`);
    assert.equal((await t.state()).element?.text, "Else", "picked still");
    await t.page.evaluate(() => globalThis.editor.undo());
    await t.idle();
    assert.equal(t.src("App.tsx"), more);
  } finally {
    writeFileSync(file, t.first.app);
    await t.page.waitForTimeout(1500);
    for (const f of t.page.frames())
      await f.evaluate(() => {
        if (window.seen) window.seen.over = true;
      });
  }
};

/** What a live page gives as its picture is what is on it, but for what
 * someone typed. */
const pictures = async (t) => {
  await t.home.locator("#first").evaluate((el) => {
    el.insertAdjacentHTML("afterend", '<input id="typed" />');
    document.getElementById("typed").value = "a secret";
  });
  const at = await t.home.locator("#card").evaluate((el) => {
    const r = el.getBoundingClientRect();
    const { backgroundColor } = getComputedStyle(el);
    return { x: r.right - 12, y: r.y + r.height / 2, backgroundColor };
  });
  const [size, rgb] = await t.page.evaluate(async ({ x, y }) => {
    const board = document.querySelector("atom-canvas");
    const picture = await new Promise((done) => {
      board.addEventListener("pictured", ({ detail }) => {
        if (detail.key === "home") done(detail.picture);
      });
      board.pictures = true;
      board.tiles = [...board.tiles];
    });
    board.pictures = false;
    const image = new Image();
    image.src = picture;
    await image.decode();
    const canvas = document.createElement("canvas");
    canvas.width = image.width;
    canvas.height = image.height;
    const pen = canvas.getContext("2d");
    pen.drawImage(image, 0, 0);
    const k = image.width / board.size[0];
    const dot = pen.getImageData(x * k, y * k, 1, 1).data;
    return [[image.width, image.height], [...dot].slice(0, 3)];
  }, at);
  assert.deepEqual(size, [640, 448]);
  const wanted = at.backgroundColor.match(/\d+/g).slice(0, 3).map(Number);
  for (const [i, c] of rgb.entries())
    assert(Math.abs(c - wanted[i]) < 6, `${rgb} is not ${wanted}`);
  await t.home.locator("#typed").evaluate((el) => el.remove());
};

/** Several elements, picked with Shift: changed, moved and taken away
 * together, each time as one step to undo. */
const several = async (t) => {
  const more = async (sel) => {
    await t.page.keyboard.down("Shift");
    await t.page.mouse.click(...(await t.at(sel)));
    await t.page.keyboard.up("Shift");
  };
  const count = (n) =>
    t.page.waitForFunction((n) => {
      const { element, also, can } = globalThis.editor.state;
      return can && (element ? 1 : 0) + also.length === n;
    }, n);
  await t.pick("#count");
  await more("#first");
  await count(2);
  const bar = t.page.locator("atom-canvas-toolbar");
  await bar.getByText("2 picked").waitFor();
  await bar.getByRole("button", { name: "Padding" }).click();
  await bar.getByRole("button", { name: "Padding 12" }).click();
  await t.idle();
  if (show) await t.page.screenshot({ path: join(show, "several.png") });
  assert.equal(t.src("App.tsx").match(/padding: 12/g)?.length, 2);
  assert.equal((await t.state()).undoable, 1);
  await count(2);
  // Both before the box, in the order they have on the page.
  const [x, y] = await t.at("#card", 0.5, 0.05);
  await t.drag(await t.at("#count"), [x, y]);
  const order = await t.home
    .locator("main > [id]")
    .evaluateAll((all) => all.map((e) => e.id));
  assert(order.indexOf("first") < order.indexOf("count"), `${order}`);
  assert.equal(order.indexOf("count") + 1, order.indexOf("card"), `${order}`);
  await count(2);
  // One of them again: it is dropped.
  await more("#first");
  await count(1);
  await more("#first");
  await count(2);
  await t.page.keyboard.press("Delete");
  await t.idle();
  assert.doesNotMatch(t.src("App.tsx"), /id="(first|count)"/);
};

/** What the toolbar adds and boxes. */
const adds = async (t) => {
  const bar = t.page.locator("atom-canvas-toolbar");
  await t.pick("#first");
  await bar.getByRole("button", { name: "Add", exact: true }).click();
  await bar
    .getByRole("group", { name: "Add after it" })
    .getByRole("button", { name: "Heading" })
    .click();
  await t.idle();
  assert.match(t.src("App.tsx"), /First words<\/p>\s*<h2[^>]*>Heading<\/h2>/);
  await t.pick("#first");
  await bar.getByRole("button", { name: "Group" }).click();
  await t.idle();
  assert.match(t.src("App.tsx"), /<div>\s*<p id="first">/);
};

/** Work on an element is shown about it, also where its screen is not the
 * one selected, and by the screen's title. */
const works = async (t) => {
  await t.page.evaluate(() => {
    const board = document.querySelector("atom-canvas");
    board.selected = null;
    board.tiles = board.tiles.map((tile) =>
      tile.key === "home" ? { ...tile, work: "Working" } : tile,
    );
    board.pins = [
      { key: "a", tile: "home", at: null, selector: "#card", working: true },
      { key: "b", tile: "home", at: null, selector: "#first", label: "1" },
    ];
  });
  const box = t.page.locator("atom-canvas .over > .work");
  await box.waitFor();
  const [a, b] = [
    await box.boundingBox(),
    await t.home.locator("#card").boundingBox(),
  ];
  for (const k of ["x", "y", "width", "height"])
    assert(Math.abs(a[k] - b[k]) < 2, `${k}: ${a[k]} is not ${b[k]}`);
  assert.equal(await t.page.locator("atom-canvas .pin").count(), 0);
  if (show) await t.page.screenshot({ path: join(show, "work.png") });
  await t.page.getByText("Working").waitFor();
  await t.page.evaluate(() => {
    const board = document.querySelector("atom-canvas");
    board.pins = [];
    board.tiles = board.tiles.map(({ work, ...tile }) => tile);
    board.selected = "home";
  });
  await box.waitFor({ state: "detached" });
};

const line = (text, has) => text.split("\n").findIndex((l) => l.includes(has));

/** The theme's `name`, which `sel` has as its background: tried on every
 * screen, written, and undone among the other changes. */
const themed = (name, sel, value) => async (t) => {
  const other = t.page.frameLocator('iframe[title="Other"]');
  const on = (rgb) =>
    Promise.all(
      [t.home, other].map((f) =>
        f
          .locator(sel)
          .first()
          .evaluate(async (e, rgb) => {
            const now = () => getComputedStyle(e).backgroundColor;
            for (let i = 0; i < 100 && now() !== rgb; i++)
              await new Promise((r) => setTimeout(r, 50));
            return now();
          }, rgb),
      ),
    );
  const both = async (rgb) => assert.deepEqual(await on(rgb), [rgb, rgb]);
  const rgb = (hex) =>
    `rgb(${[1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16)).join(", ")})`;
  const css = t.src("theme.css");
  const was = new RegExp(`${name}: (#\\w+)`).exec(css)[1];
  await both(rgb(was));
  await t.pick(sel);
  const { ref } = (await t.state()).element;
  const tried = (values) =>
    t.page.evaluate((v) => globalThis.editor.tryTheme(v), values);
  await tried({ [name]: "#ff0000" });
  await both("rgb(255, 0, 0)");
  assert.equal(t.src("theme.css"), css, "only tried");
  await t.page.evaluate(
    ([name, value, was]) =>
      globalThis.editor.theme({ [name]: value }, { [name]: was }),
    [name, value, was],
  );
  assert.equal(t.src("theme.css"), css.replace(was, value));
  await both(rgb(value));
  assert.equal((await t.state()).element.ref, ref, "it stays picked");
  await t.page.evaluate(() => globalThis.editor.duplicate());
  await t.idle();
  for (const _ of [1, 2]) {
    await t.page.evaluate(() => globalThis.editor.undo());
    await t.idle();
  }
  assert.equal(t.src("theme.css"), css);
  await both(rgb(was));
  await t.page.evaluate(() => globalThis.editor.redo());
  await t.idle();
  await both(rgb(value));
};

/** Note what `read` gives of an element of the page at each frame, until what
 * this gives is called: each value once, as they came. */
const watch = async (t, sel, read) => {
  await t.home.locator("body").evaluate(
    (_, [sel, read]) => {
      const seen = [];
      const of = new Function("e", `return ${read}`);
      window.watched = seen;
      const look = () => {
        if (window.watched !== seen) return;
        const now = [...document.querySelectorAll(sel)]
          .filter((e) => e.getClientRects().length)
          .map(of)
          .join(" | ");
        if (seen.at(-1) !== now) seen.push(now);
        requestAnimationFrame(look);
      };
      look();
    },
    [sel, read],
  );
  return () =>
    t.home.locator("body").evaluate(() => {
      const seen = window.watched;
      window.watched = null;
      return seen;
    });
};

const waits = [
  [
    "what waits is on every screen, written once, and nobody sees it be",
    async (t) => {
      const other = t.page.frameLocator('iframe[title="Other"]');
      const [app, kit] = [t.src("App.tsx"), t.src("kit.tsx")];
      const writes = t.writes.length;
      await t.pick("#first");
      await t.page.evaluate(() => {
        const e = globalThis.editor;
        e.look({ padding: "20px" });
        e.words("Other words");
      });
      await t.drawn();
      // To another place, which the framework has to be told of.
      const to = await t.at("#first", 0.3, 0.1);
      await t.pick("#card", 0.5, 0.8);
      await t.carry(await t.at("#card", 0.5, 0.8), to);
      await t.pick("h1");
      await t.page.evaluate(() => globalThis.editor.words("Starred"));
      await t.pick("#second");
      await t.page.evaluate(() => globalThis.editor.remove());
      await t.pick("header");
      await t.page.evaluate(() => globalThis.editor.look({ gap: "40px" }));
      await t.drawn();
      const read =
        "e.innerText + getComputedStyle(e).padding + getComputedStyle(e).gap + Math.round(e.getBoundingClientRect().y)";
      const all = "main > *, h1";
      const seen = await watch(t, all, read);
      const elsewhere = await watch({ home: other }, all, read);
      assert.equal(t.src("App.tsx"), app, "nothing is written yet");
      assert.equal((await t.state()).undoable, 6);
      await t.idle();
      await t.page.waitForTimeout(500);
      for (const shown of [await seen(), await elsewhere()]) {
        assert.equal(shown.length, 1, JSON.stringify(shown, null, 1));
        assert.match(shown[0], /Starred.*In a card.*Other words/s);
      }
      // Now by the source: no draft is on the page, and none on the board.
      const at = `src/App.tsx:${line(t.src("App.tsx"), "Other words") + 1}:6`;
      assert.equal(
        await t.home.locator("#first").getAttribute("data-at"),
        at,
        t.src("App.tsx"),
      );
      assert.equal(await t.home.locator("#second").count(), 0);
      assert.equal(await t.page.evaluate(() => board.drafts.length), 0);
      const [wrote, ...more] = t.writes.slice(writes);
      assert.deepEqual(
        [wrote.toSorted(), more],
        [["src/App.tsx", "src/kit.tsx"], []],
      );
      assert.notEqual(t.src("kit.tsx"), kit);
      assert.equal((await t.state()).undoable, 6, "each is a step still");
    },
  ],
  [
    "it is undone and done again across what was written",
    async (t) => {
      const run = (name, ...of) =>
        t.page.evaluate(
          ([name, of]) => {
            globalThis.editor[name](...of);
            return globalThis.editor.idle();
          },
          [name, of],
        );
      const css = (k) =>
        t.home.locator("#first").evaluate((e, k) => getComputedStyle(e)[k], k);
      const steps = async () => {
        const { undoable, redoable } = await t.state();
        return [undoable, redoable];
      };
      await t.pick("#first");
      await run("look", { padding: "4px" });
      await run("look", { padding: "8px" });
      await run("words", "Uno");
      await run("undo");
      assert.equal(await t.home.locator("#first").innerText(), "First words");
      assert.deepEqual(await steps(), [2, 1]);
      assert.equal(t.src("App.tsx"), t.first.app);
      assert.equal((await t.state()).element.words, "First words");
      await t.idle();
      const two = t.src("App.tsx");
      assert.match(two, /<p style=\{\{ padding: 8 \}\} id="first">First/);
      // Undone before the write, and done again after it.
      await run("redo");
      assert.match(t.src("App.tsx"), /padding: 8 \}\} id="first">Uno</);
      assert.deepEqual(await steps(), [3, 0]);
      await run("undo");
      await run("undo");
      assert.match(t.src("App.tsx"), /padding: 4 /);
      assert.equal(await css("padding"), "4px");
      assert.deepEqual(await steps(), [1, 2]);
      await run("redo");
      assert.equal(t.src("App.tsx"), two);
      // Another change: what was undone does not follow from it.
      await run("undo");
      await run("look", { color: "red" });
      assert.deepEqual(await steps(), [2, 0]);
      await run("undo");
      assert.deepEqual(await steps(), [1, 1]);
      await run("redo");
      await t.idle();
      assert.match(t.src("App.tsx"), /padding: 4, color: "red"/);
      // A copy is written at once, after what waits.
      await run("words", "Due");
      await run("duplicate");
      assert.equal(t.src("App.tsx").match(/>Due</g).length, 2);
      assert.deepEqual(await steps(), [4, 0]);
    },
  ],
  [
    "someone else writes the file while changes wait",
    async (t) => {
      const file = join(t.root, "src/App.tsx");
      const run = (name, ...of) =>
        t.page.evaluate(
          ([name, of]) => {
            globalThis.editor[name](...of);
            return globalThis.editor.idle();
          },
          [name, of],
        );
      try {
        await t.pick("#first");
        await run("look", { padding: "20px" });
        await t.pick("#count");
        await run("look", { padding: "30px" });
        const theirs = t.first.app
          .replace("First words", "Theirs")
          .replace("</main>", "  <hr />\n    </main>");
        writeFileSync(file, theirs);
        await t.home.locator("hr").waitFor();
        await t.page.waitForTimeout(200);
        // Another file's change, or another text's, has no draft on it.
        assert.equal(
          await t.home.locator("#first").getAttribute("style"),
          null,
        );
        await t.idle();
        const now = t.src("App.tsx");
        assert.equal(
          now,
          theirs.replace(
            '<p id="count"',
            '<p style={{ padding: 30 }} id="count"',
          ),
        );
        const { refused, undoable } = await t.state();
        assert.match(refused.why, /changed since it was picked/);
        assert.equal(undoable, 1);
        await run("undo");
        assert.equal(t.src("App.tsx"), theirs);
      } finally {
        writeFileSync(file, t.first.app);
        await t.home.getByText("First words").waitFor();
        // Vite misses a change that comes right after another.
        await t.page.waitForTimeout(200);
      }
    },
  ],
];

await on("plain", [
  ...(later ? waits : []),
  ["a page that loads again is not seen to", reloads],
  ["a live page gives its picture", pictures],
  ["several are changed, moved and taken away together", several],
  ["the toolbar adds and boxes", adds],
  ["work on an element is shown about it", works],
  [
    "a value of the theme is tried on every screen, written and undone",
    themed("--soft", "#card", "#0000ff"),
  ],
  [
    "an element is picked with one click, and the app never hears of it",
    async (t) => {
      await t.pick("button");
      const { element } = await t.state();
      assert.equal(element.name, "Button");
      assert.deepEqual(
        element.marks.map((m) => [m.name, m.whole]).slice(0, 2),
        [
          ["button", true],
          ["Button", true],
        ],
      );
      assert.equal(await t.home.locator("#count").innerText(), "Pressed 0");
      if (show) await t.page.screenshot({ path: join(show, "picked.png") });
    },
  ],
  [
    "words are typed over in place, beside a value of code too",
    async (t) => {
      await t.page.mouse.dblclick(...(await t.at("#first")));
      await t.page.waitForFunction(() => globalThis.editor.state.typing);
      await t.page.keyboard.type("New words & more");
      await t.page.keyboard.press("Enter");
      await t.page.waitForTimeout(50);
      await t.idle();
      assert.equal(
        t.src("App.tsx"),
        t.first.app.replace("First words", "New words & more"),
      );
      await t.home.locator("#first", { hasText: "New words & more" }).waitFor();
      // Escape puts it back.
      await t.page.mouse.dblclick(...(await t.at("#first")));
      await t.page.waitForFunction(() => globalThis.editor.state.typing);
      await t.page.keyboard.type("No");
      await t.page.keyboard.press("Escape");
      await t.page.waitForTimeout(100);
      assert.equal(
        await t.home.locator("#first").innerText(),
        "New words & more",
      );
    },
  ],
  [
    "words that a component is given are changed where they are given",
    async (t) => {
      // The toolbar of what was picked lies over it.
      await t.page.keyboard.press("Escape");
      await t.page.waitForTimeout(60);
      await t.page.mouse.dblclick(...(await t.at("h1")));
      await t.page.waitForFunction(() => globalThis.editor.state.typing);
      await t.page.keyboard.type("Starred");
      await t.page.keyboard.press("Enter");
      await t.page.waitForTimeout(50);
      await t.idle();
      assert.equal(
        t.src("App.tsx"),
        t.first.app.replace('title="Favorites"', 'title="Starred"'),
      );
      assert.equal(t.src("kit.tsx"), t.first.kit);
    },
  ],
  [
    "a button takes spaces while it is typed in, and is not pressed",
    async (t) => {
      await t.page.mouse.dblclick(...(await t.at("button")));
      await t.page.waitForFunction(() => globalThis.editor.state.typing);
      await t.page.keyboard.type("Add it now");
      await t.page.keyboard.press("Enter");
      await t.page.waitForTimeout(50);
      await t.idle();
      assert.equal(
        t.src("App.tsx"),
        t.first.app.replace("Add a favorite", "Add it now"),
      );
      assert.equal(await t.home.locator("#count").innerText(), "Pressed 0");
    },
  ],
  [
    "a look is written as the element's style, with the theme's variables",
    async (t) => {
      await t.pick("#first");
      const bar = t.page.locator("atom-canvas-toolbar");
      await bar.getByRole("button", { name: "Fill" }).click();
      await bar.getByRole("button", { name: "Fill danger" }).click();
      await t.idle();
      const panel = t.page.locator("atom-canvas-inspector");
      const n = async (name, value) => {
        const field = panel.getByLabel(`${name} in pixels`);
        await field.fill(value);
        await field.press("Enter");
      };
      await n("Padding", "12");
      await n("Corners", "8");
      await t.idle();
      if (show) await t.page.screenshot({ path: join(show, "looks.png") });
      assert.equal(
        t.src("App.tsx"),
        t.first.app.replace(
          '<p id="first"',
          '<p style={{ backgroundColor: "var(--danger)", padding: 12, borderRadius: 8 }} id="first"',
        ),
      );
      const css = await t.home
        .locator("#first")
        .evaluate((e) => getComputedStyle(e).backgroundColor);
      assert.equal(css, "rgb(180, 35, 24)");
    },
  ],
  [
    "a colour outside the theme is shown as it is chosen, then written",
    async (t) => {
      await t.pick("#first");
      const bar = t.page.locator("atom-canvas-toolbar");
      await bar.getByRole("button", { name: "Fill" }).click();
      const any = bar.getByLabel("Fill another colour");
      const fill = () =>
        t.home
          .locator("#first")
          .evaluate((e) => getComputedStyle(e).backgroundColor);
      const was = await fill();
      const choose = (value, type) =>
        any.evaluate(
          (e, [value, type]) => {
            e.focus();
            e.value = value;
            e.dispatchEvent(new Event(type, { bubbles: true }));
          },
          [value, type],
        );
      const shows = async (colour) => {
        for (let i = 0; i < 40 && (await fill()) !== colour; i++)
          await t.page.waitForTimeout(50);
        assert.equal(await fill(), colour);
      };
      // The picker would close if its field were drawn anew.
      const field = await any.elementHandle();
      await choose("#112233", "input");
      await shows("rgb(17, 34, 51)");
      await t.page.evaluate(() =>
        globalThis.editor.dispatchEvent(new Event("change")),
      );
      await t.page.waitForTimeout(100);
      assert(await field.evaluate((e) => e.isConnected), "it is kept");
      assert.equal(t.src("App.tsx"), t.first.app, "nothing is written yet");
      // Left without a choice, it is as it was.
      await any.evaluate((e) => e.blur());
      await shows(was);
      await choose("#0a7d55", "input");
      await choose("#0a7d55", "change");
      await t.idle();
      if (show) await t.page.screenshot({ path: join(show, "colour.png") });
      assert(
        t
          .src("App.tsx")
          .includes('<p style={{ backgroundColor: "#0a7d55" }} id="first"'),
        t.src("App.tsx"),
      );
      await shows("rgb(10, 125, 85)");
      // The panel has one for each too.
      const text = t.page
        .locator("atom-canvas-inspector")
        .getByLabel("Text another colour");
      await text.fill("#fedcba");
      await t.idle();
      assert(t.src("App.tsx").includes('color: "#fedcba"'), t.src("App.tsx"));
    },
  ],
  [
    "a product's own mark and word are on what asks its agent",
    async (t) => {
      await t.pick("#first");
      const ask = t.page
        .locator("atom-canvas-toolbar")
        .getByRole("toolbar")
        .getByRole("button", { name: "Ask for a change" });
      await ask.waitFor();
      const mark = await t.page
        .locator('atom-canvas-toolbar [slot="agent"]')
        .boundingBox();
      assert.equal(mark?.width, 18);
    },
  ],
  [
    "the menu of what is picked stays in one place, with what it opens on it",
    async (t) => {
      const menu = t.page.locator("atom-canvas-toolbar");
      const bar = menu.getByRole("toolbar");
      const away = menu.getByRole("button", { name: "Out of view" });
      const host = await t.page.locator("atom-canvas").boundingBox();
      const move = (dx) =>
        t.page.evaluate(async (dx) => {
          const b = document.querySelector("atom-canvas");
          const v = b.view;
          b.look({ ...v, x: v.x + dx });
          await new Promise((r) => setTimeout(r, 200));
        }, dx);
      await t.pick("#first");
      await t.page.waitForTimeout(250);
      const there = await bar.boundingBox();
      assert(there.y + there.height <= host.y + host.height);
      assert(there.x >= host.x && there.x + there.width <= host.x + host.width);
      // With the menu by the click out of view, what the bar opens is on it.
      await move(-3000);
      await bar.getByRole("button", { name: "Ask for a change" }).click();
      await t.page.waitForTimeout(250);
      const note = await menu.getByRole("group", { name: "agent" });
      const above = await note.boundingBox();
      assert(above.y + above.height < there.y, "it is on the menu");
      await move(3000);
      if (show) await t.page.screenshot({ path: join(show, "dock.png") });
      for (const by of [-300, -2900, 700]) {
        await move(by);
        assert.deepEqual(await bar.boundingBox(), there, `moved by ${by}`);
        assert.deepEqual(await note.boundingBox(), above, `moved by ${by}`);
        assert.equal(await away.count(), by === -300 ? 0 : 1, `by ${by}`);
      }
      if (show) await t.page.screenshot({ path: join(show, "away.png") });
      // Back to what it is about.
      await away.click();
      await away.waitFor({ state: "hidden" });
      await t.page.waitForTimeout(300);
      const [x, y] = await t.at("#first");
      assert(x > host.x && x < host.x + host.width && y > host.y);
      // In less room it is no wider than that.
      await t.page.setViewportSize({ width: 760, height: 800 });
      await t.page.waitForTimeout(200);
      const small = await bar.boundingBox();
      const room = await t.page.locator("atom-canvas").boundingBox();
      assert(small.x >= room.x && small.x + small.width <= room.x + room.width);
      assert(small.height < there.height, "in one row");
      if (show) await t.page.screenshot({ path: join(show, "narrow.png") });
      await t.page.setViewportSize({ width: 1600, height: 1000 });
      await t.zoom(1);
    },
  ],
  [
    "a click has a small menu by it, which keeps its place on the page",
    async (t) => {
      const menu = t.page.locator("atom-canvas-toolbar");
      const quick = menu.getByRole("group", { name: "At the pointer" });
      const note = menu.getByRole("group", { name: "For the agent" });
      const bar = menu.getByRole("toolbar");
      const host = await t.page.locator("atom-canvas").boundingBox();
      const pan = async (dy) => {
        await t.page.evaluate((dy) => {
          const b = document.querySelector("atom-canvas");
          b.look({ ...b.view, y: b.view.y + dy });
        }, dy);
        await t.page.waitForTimeout(150);
      };
      const inside = (b) =>
        b.x >= host.x &&
        b.y >= host.y &&
        b.x + b.width <= host.x + host.width &&
        b.y + b.height <= host.y + host.height;
      const settled = () => t.page.waitForTimeout(450);
      for (const x of [0.1, 0.95]) {
        await t.pick("#first", x);
        await quick.waitFor();
        await settled();
        const [at, b] = [await t.at("#first", x), await quick.boundingBox()];
        assert(inside(b), JSON.stringify(b));
        assert(b.y - at[1] > 0 && b.y - at[1] < 40, "by the pointer");
        assert(b.height < 50 && b.width < 300, "small");
        const mark = await quick.locator(".ask .mark").boundingBox();
        assert(mark.width <= 16 && mark.height <= 16, "in the menu's size");
      }
      await quick.getByRole("button", { name: "Ask for a change" }).click();
      await note.waitFor();
      await t.page.keyboard.type("Larger");
      await settled();
      if (show) await t.page.screenshot({ path: join(show, "near.png") });
      const [q, n] = [await quick.boundingBox(), await note.boundingBox()];
      assert(inside(n) && n.y >= q.y + q.height && n.y < q.y + q.height + 12);
      const boxes = async () => {
        const all = [await quick.boundingBox(), await note.boundingBox()];
        return all.flatMap((b) => [b.x, b.y].map(Math.round));
      };
      const [x0, y0, x1, y1] = await boxes();
      const by = async (dx, dy) => {
        await t.page.waitForTimeout(150);
        const now = await boxes();
        const want = [x0 + dx, y0 + dy, x1 + dx, y1 + dy];
        const off = now.map((v, i) => Math.abs(v - want[i]));
        assert(Math.max(...off) <= 1, JSON.stringify([now, want]));
      };
      await pan(-150);
      await by(0, -150);
      // Out of the view as well, and typing there does not bring it back.
      await pan(-3000);
      await t.page.keyboard.type("?");
      await by(0, -3150);
      await pan(3150);
      await by(0, 0);
      // By the wheel, with the pointer on what is moved.
      await t.page.mouse.move(q.x + 30, q.y + 10);
      for (let i = 0; i < 4; i++) await t.page.mouse.wheel(0, 25);
      await t.page.waitForTimeout(150);
      const wheeled = (await boxes())[1] - y0;
      // A little less than a page would scroll.
      assert.equal(wheeled, -60);
      await pan(60);
      // With what the page scrolls.
      const first = await t.at("#first");
      await t.home.locator("body").evaluate(() => {
        document.body.style.paddingBottom = "3000px";
      });
      await t.page.mouse.move(first[0], first[1]);
      await t.page.mouse.wheel(0, 40);
      await t.page.waitForTimeout(400);
      const [, scrolled] = await t.at("#first");
      assert(scrolled < first[1] - 5, "scrolled");
      await by(0, Math.round(scrolled - first[1]));
      await t.home.locator("body").evaluate(() => {
        document.scrollingElement.scrollTop = 0;
        document.body.style.paddingBottom = "";
      });
      await t.page.waitForTimeout(400);
      await by(0, 0);
      // A press elsewhere closes both, on the board too; what moves it, not.
      const empty = [host.x + 12, host.y + 300];
      await t.page.mouse.move(...empty);
      await t.page.mouse.down();
      await t.page.mouse.move(empty[0], empty[1] + 30, { steps: 4 });
      await t.page.mouse.up();
      await by(0, 30);
      await t.page.mouse.click(...empty);
      await note.waitFor({ state: "detached" });
      await quick.waitFor({ state: "detached" });
      await pan(-30);
      await t.pick("#first");
      await quick.waitFor();
      await pan(-3000);
      // Then it is asked on the bar.
      await bar.getByRole("button", { name: "Ask for a change" }).click();
      await settled();
      const [on, under] = [await note.boundingBox(), await bar.boundingBox()];
      await pan(3000);
      assert(on.y + on.height < under.y && on.y + on.height > under.y - 20);
      assert.equal(await note.getByRole("textbox").inputValue(), "Larger?");
      await note.getByRole("textbox").fill("");
      await t.page.keyboard.press("Escape");
      // The other button picks, and has it too; keys pick without it.
      await t.page.mouse.click(...(await t.at("#second")), { button: "right" });
      await quick.waitFor();
      assert.equal((await t.state()).element.words, "Second words");
      await settled();
      await t.page.evaluate(() => globalThis.editor.goto("previous"));
      await quick.waitFor({ state: "detached" });
      // Low on the board it is over the pointer, and clear of the bar.
      await pan(690);
      await t.pick("#first", 0.3);
      await quick.waitFor();
      await settled();
      const low = await quick.boundingBox();
      if (show) await t.page.screenshot({ path: join(show, "low.png") });
      assert(low.y + low.height < (await t.at("#first"))[1], "over it");
      assert(low.y + low.height < (await bar.boundingBox()).y);
      await t.zoom(1);
    },
  ],
  [
    "what is drawn around an element goes with it, whatever moved that",
    async (t) => {
      await t.page.evaluate(() =>
        document.querySelector("atom-canvas").addEventListener("box", (e) => {
          globalThis.box = e.detail.rect;
        }),
      );
      await t.pick("#second");
      const top = () =>
        t.home
          .locator("#second")
          .evaluate((e) => e.getBoundingClientRect().top);
      const was = await top();
      // In the sheet, as a theme is tried: no observer hears of that.
      const css = async (text) => {
        await t.home.locator("body").evaluate((_, text) => {
          const sheet = new CSSStyleSheet();
          sheet.replaceSync(text);
          document.adoptedStyleSheets = [sheet];
        }, text);
        await t.page.waitForTimeout(900);
      };
      await css("#first { margin-bottom: 57px; transition: margin 300ms }");
      const now = await top();
      assert(now > was + 20, `${was} ${now}`);
      assert.equal(await t.page.evaluate(() => globalThis.box.y), now);
      await css("");
    },
  ],
  [
    "a component that hands on its props is styled where it is used",
    async (t) => {
      await t.pick("button");
      await t.page.evaluate(() => globalThis.editor.look({ gap: "4px" }));
      await t.idle();
      assert.match(
        t.src("App.tsx"),
        /<Button style=\{\{ gap: 4 \}\} className="btn"/,
      );
      assert.equal(t.src("kit.tsx"), t.first.kit);
    },
  ],
  [
    "nothing is drawn while nothing changes",
    async (t) => {
      await t.pick("#card", 0.5, 0.8);
      await t.page.waitForTimeout(300);
      const frames = await t.home.locator("body").evaluate(async () => {
        let n = 0;
        const real = globalThis.requestAnimationFrame;
        globalThis.requestAnimationFrame = (f) => {
          n++;
          return real(f);
        };
        await new Promise((r) => setTimeout(r, 400));
        globalThis.requestAnimationFrame = real;
        return n;
      });
      assert(frames <= 1, `${frames} frames`);
    },
  ],
  [
    "it is sized by its corner, and by an edge",
    async (t) => {
      await t.pick("#card", 0.5, 0.8);
      const [x, y] = await t.at("#card", 1, 1);
      await t.drag([x, y], [x + 61, y + 33]);
      assert.match(
        t.src("App.tsx"),
        /<section style=\{\{ width: 461, height: 113 \}\} id="card"/,
      );
      const [e, m] = await t.at("#card", 1, 0.5);
      await t.drag([e, m], [e - 100, m]);
      assert.match(t.src("App.tsx"), /style=\{\{ width: 361, height: 113 \}\}/);
    },
  ],
  [
    "it is dragged past another, with what shows it at times",
    async (t) => {
      await t.pick("#second");
      const to = await t.at("#first", 0.3, 0.2);
      await t.drag(await t.at("#second", 0.05), to);
      const now = t.src("App.tsx");
      assert(
        line(now, "Second words") === line(t.first.app, "First words"),
        now,
      );
      assert(now.includes('{open && <p id="second">'));
      // It stays picked, though React drew it into another place.
      assert.equal((await t.state()).element.words, "Second words");
      // And goes on from there.
      await t.page.keyboard.press("Control+d");
      await t.idle();
      assert.equal(t.src("App.tsx").match(/Second words/g).length, 2);
    },
  ],
  [
    "it is nudged by pixels with Alt",
    async (t) => {
      await t.pick("#card", 0.5, 0.8);
      const [x, y] = await t.at("#card", 0.5, 0.8);
      await t.drag([x, y], [x + 24, y + 10], "Alt+Shift");
      assert.match(
        t.src("App.tsx"),
        /<section style=\{\{ translate: "24px 10px" \}\} id="card"/,
      );
    },
  ],
  [
    "on the grid it is nudged and sized to whole steps of what holds it",
    async (t) => {
      const grid = (on) =>
        t.page.evaluate((on) => {
          document.querySelector("atom-canvas").grid = on;
        }, on);
      await grid(true);
      // Alone on the page: a line of what is around it comes before the grid,
      // and where text ends is up to the machine's fonts.
      await t.home.locator("head").evaluate((head) => {
        const alone = document.createElement("style");
        alone.id = "alone";
        alone.textContent =
          "main > :not(#card) { display: none } #card { height: 120px }";
        head.append(alone);
      });
      try {
        const inside = () =>
          t.home.locator("#card").evaluate((el) => {
            const [r, p] = [el, el.parentElement].map((e) =>
              e.getBoundingClientRect(),
            );
            const s = getComputedStyle(el.parentElement);
            const pad = (side) =>
              parseFloat(s[`padding${side}`]) +
              parseFloat(s[`border${side}Width`]);
            return [r.x - p.x - pad("Left"), r.y - p.y - pad("Top"), r.width];
          });
        const whole = (n) => Math.abs(n / 8 - Math.round(n / 8)) < 0.07;
        const first = await inside();
        await t.pick("#card", 0.5, 0.8);
        const [x, y] = await t.at("#card", 0.5, 0.8);
        await t.drag([x, y], [x + 27, y + 13], "Alt");
        const now = await inside();
        assert(whole(now[0]) && whole(now[1]), String(now));
        assert(now[0] - first[0] >= 20 && now[1] - first[1] >= 6, String(now));
      } finally {
        await t.home.locator("#alone").evaluate((alone) => alone.remove());
        await grid(false);
      }
    },
  ],
  [
    "moved freely it comes in line with what is around it",
    async (t) => {
      const free = (on) =>
        t.page.evaluate((on) => {
          document.querySelector("atom-canvas").free = on;
        }, on);
      await free(true);
      try {
        await t.pick("#card", 0.5, 0.8);
        const [x, y] = await t.at("#card", 0.5, 0.8);
        const z = await t.page.evaluate(
          () => document.querySelector("atom-canvas").zoomLevel,
        );
        // Beside its column by less than counts: it stays in line with that.
        await t.drag([x, y], [x + 3 * z, y + 37 * z]);
        assert.match(
          t.src("App.tsx"),
          /<section style=\{\{ translate: "0px [34]\d(\.\d+)?px" \}\} id="card"/,
        );
      } finally {
        await free(false);
      }
    },
  ],
  [
    "rows keep their order, and the page says why",
    async (t) => {
      await t.pick("li");
      const { can, element } = await t.state();
      assert.match(can.remove, /row of a list/);
      assert.equal(element.same, 3);
      await t.drag(
        await t.at("li", 0.5),
        await t.at("li:nth-child(3)", 0.5, 0.9),
      );
      const { refused } = await t.state();
      assert.match(refused.why, /row of a list/);
      assert.equal(t.src("App.tsx"), t.first.app);
      if (show) await t.page.screenshot({ path: join(show, "refused.png") });
    },
  ],
  [
    "changes made one on another are all written, in order",
    async (t) => {
      await t.pick("#first");
      await t.page.evaluate(() => {
        const e = globalThis.editor;
        e.look({ padding: "4px" });
        e.look({ padding: "8px" });
        e.duplicate();
        e.look({ gap: "2px" });
        e.words("Copy");
      });
      await t.idle();
      const now = t.src("App.tsx");
      assert(
        now.includes(`<p style={{ padding: 8 }} id="first">First words</p>
      <p style={{ padding: 8, gap: 2 }} id="first">Copy</p>`),
        now,
      );
    },
  ],
  [
    "another can be picked and changed while the page is behind",
    async (t) => {
      await t.pick("#first");
      const to = await t.at("#second", 0.05);
      // At several moments of the write, for each to be met.
      for (const ms of [0, 15, 40, 80, 140, 220]) {
        await t.pick("#first");
        const { ref } = (await t.state()).element;
        await t.page.evaluate(() => globalThis.editor.duplicate());
        await t.page.waitForTimeout(ms);
        await t.page.mouse.click(...to);
        // The copy may be there by now, which is picked already.
        await t.page
          .waitForFunction(
            (ref) => globalThis.editor.state.element?.ref !== ref,
            ref,
            { timeout: 200 },
          )
          .catch(() => {});
        await t.page.evaluate(() => globalThis.editor.look({ gap: "2px" }));
        await t.idle();
        // The one that is picked, that one alone.
        const on = (await t.state()).element.words;
        const now = t.src("App.tsx");
        const styled = now.split("\n").filter((l) => l.includes("gap: 2"));
        assert.equal(styled.length, 1, `after ${ms} ms: ${now}`);
        assert(styled[0].includes(on), `after ${ms} ms, ${on}: ${now}`);
        await t.undoAll();
      }
    },
  ],
  [
    "it goes with Delete, and nothing else is picked in its place",
    async (t) => {
      await t.pick("#first");
      await t.page.keyboard.press("Delete");
      await t.idle();
      assert.equal(
        t.src("App.tsx"),
        t.first.app.replace('      <p id="first">First words</p>\n', ""),
      );
      assert.equal((await t.state()).element, null);
      await t.page.keyboard.press("Delete");
      await t.page.keyboard.press("Control+z");
      await t.idle();
      assert.equal(t.src("App.tsx"), t.first.app);
      await t.page.keyboard.press("Control+Shift+z");
      await t.idle();
      assert(!t.src("App.tsx").includes("First words"));
    },
  ],
  [
    "what someone else put in its place is left alone, and it is found again",
    async (t) => {
      const file = join(t.root, "src/App.tsx");
      try {
        await t.pick("#first");
        const { element } = await t.state();
        assert.deepEqual(
          element.marks.map((m) => m.version),
          [t.first.app, t.src("main.tsx")].map(versionOf),
        );
        // Written and deleted before the page can show it.
        const other = t.first.app.replace("First words", "Not to lose");
        assert.notEqual(other, t.first.app);
        writeFileSync(file, other);
        await t.page.evaluate(() => globalThis.editor.remove());
        await t.idle();
        assert.equal(t.src("App.tsx"), other);

        // Moved down by a line, once the page shows it: still the one.
        await t.home.getByText("Not to lose").waitFor();
        await t.pick("#second");
        const more = `// By someone else.\n${other}`;
        writeFileSync(file, more);
        await t.page.waitForFunction(
          (v) => globalThis.editor.state.element?.marks[0]?.version === v,
          versionOf(more),
        );
        await t.page.keyboard.press("Delete");
        await t.idle();
        assert.equal((await t.state()).refused, null);
        assert(!t.src("App.tsx").includes("Second words"));
        assert(t.src("App.tsx").includes("Not to lose"));
        await t.page.evaluate(() => globalThis.editor.undo());
        await t.idle();
        assert.equal(t.src("App.tsx"), more);
      } finally {
        writeFileSync(file, t.first.app);
        await t.home.getByText("First words").waitFor();
      }
    },
  ],
  [
    "keys go about the elements",
    async (t) => {
      await t.pick("#second");
      const now = async () => (await t.state()).element?.name;
      const press = async (k) => {
        await t.page.keyboard.press(k);
        await t.page.waitForTimeout(60);
      };
      await press("Shift+Enter");
      assert.equal(await now(), "App");
      await press("Enter");
      assert.equal(await now(), "Head");
      await press("Tab");
      assert.equal((await t.state()).element.words, "First words");
      await press("Shift+Tab");
      assert.equal(await now(), "Head");
      await press("Escape");
      assert.equal(await now(), undefined);
    },
  ],
  [
    "an agent is told what to change, where a hand cannot too",
    async (t) => {
      const asked = () => t.page.evaluate(() => globalThis.asked.splice(0));
      const note = t.page.getByLabel("What should change here?");
      const bar = (name) =>
        t.page
          .locator("atom-canvas-toolbar")
          .getByRole("toolbar")
          .getByRole("button", { name });
      await asked();
      await t.pick("li");
      await t.page.keyboard.press("a");
      // Its keys are the field's, and not the tools'.
      await t.page.keyboard.type("dash the Delete");
      await t.page.keyboard.press("Backspace");
      await t.page.keyboard.press("Shift+Enter");
      await t.page.keyboard.type("now");
      if (show) await t.page.screenshot({ path: join(show, "note.png") });
      await t.page.keyboard.press("Enter");
      await note.waitFor({ state: "detached" });
      assert.deepEqual(await asked(), [
        { tile: "home", name: "li", wish: "Dash the Delet\nnow", now: true },
      ]);
      // What is half written is there again after a click elsewhere.
      await t.pick("#first");
      await bar("Ask for a change").click();
      await t.page.keyboard.type("Larger");
      await t.pick("#count");
      assert.equal(await note.count(), 0);
      await t.pick("#first");
      await bar("Ask for a change").click();
      assert.equal(await note.inputValue(), "Larger");
      // It stays open as the page is drawn anew by a change.
      await t.page.evaluate(() => globalThis.editor.look({ padding: "8px" }));
      await t.idle();
      assert.equal(await note.inputValue(), "Larger");
      await t.page.getByRole("button", { name: "Add to notes" }).click();
      assert.deepEqual(await asked(), [
        { tile: "home", name: "p", wish: "Larger", now: false },
      ]);
      // Sent, it is not there again; Escape closes and asks for nothing.
      await bar("Ask for a change").click();
      assert.equal(await note.inputValue(), "");
      await t.page.keyboard.press("Escape");
      await note.waitFor({ state: "detached" });
      assert.deepEqual(await asked(), []);
    },
  ],
  [
    "a pin is on the one that was picked, of many written at one place",
    async (t) => {
      await t.pick("li:nth-child(2)");
      const { element } = await t.state();
      assert.equal(element.same, 3);
      await t.page.evaluate(({ at, selector }) => {
        globalThis.board.pins = [
          { key: "1", tile: "home", at, selector, label: "1" },
        ];
      }, element);
      const pin = await t.page.getByLabel("Note 1").boundingBox();
      const [x, y] = await t.at("li:nth-child(2)", 1, 0);
      assert(Math.abs(pin.x + pin.width / 2 - x) < 2, `${pin.x} by ${x}`);
      assert(Math.abs(pin.y + pin.height / 2 - y) < 2, `${pin.y} by ${y}`);
      // Its click is its own: what is picked stays.
      await t.page.evaluate(() => {
        globalThis.board.addEventListener(
          "pin",
          (e) => {
            globalThis.opened = e.detail.key;
          },
          { once: true },
        );
      });
      await t.page.getByLabel("Note 1").click();
      assert.equal(await t.page.evaluate(() => globalThis.opened), "1");
      assert.equal((await t.state()).element.ref, element.ref);
      await t.page.evaluate(() => {
        globalThis.board.pins = [];
      });
    },
  ],
  [
    "titles are the size to read at any zoom, over their screens",
    async (t) => {
      for (const zoom of [0.3, 1, 2]) {
        await t.zoom(zoom);
        const seen = await t.page.evaluate(() => {
          const root = globalThis.board.shadowRoot;
          const head = root.querySelector(".head");
          const box = head.getBoundingClientRect();
          const screen = root.querySelector(".screen").getBoundingClientRect();
          return {
            font: getComputedStyle(head).fontSize,
            // Drawn as large as it is shown, and not stretched.
            stretched: box.height / head.offsetHeight,
            left: box.left - screen.left,
            under: screen.top - box.bottom,
            wide: box.width / screen.width,
          };
        });
        assert.equal(seen.font, "13px");
        for (const [k, v] of Object.entries({ stretched: 1, wide: 1 }))
          assert(Math.abs(seen[k] - v) < 0.02, `${k} at ${zoom}: ${seen[k]}`);
        for (const k of ["left", "under"])
          assert(Math.abs(seen[k]) < 1, `${k} at ${zoom}: ${seen[k]}`);
      }
      await t.zoom(1);
    },
  ],
  [
    "it works the same far away",
    async (t) => {
      await t.zoom(0.25);
      await t.pick("#card", 0.5, 0.8);
      const [x, y] = await t.at("#card", 1, 1);
      await t.drag([x, y], [x + 15, y + 5]);
      const m = /width: (\d+), height: (\d+)/.exec(t.src("App.tsx"));
      assert(
        m && Math.abs(m[1] - 460) <= 8 && Math.abs(m[2] - 100) <= 8,
        t.src("App.tsx"),
      );
      if (show) await t.page.screenshot({ path: join(show, "far.png") });
      await t.undoAll();
      await t.zoom(1);
    },
  ],
]);

await on("tailwind", [
  ...(later
    ? [
        [
          "what waits becomes classes, and nobody sees it",
          async (t) => {
            const first = t.src("App.tsx");
            await t.pick("#note", 0.9);
            await t.page.evaluate(() => {
              globalThis.editor.look({ padding: "24px" });
              globalThis.editor.look({ color: "#0a7d55" });
            });
            await t.drawn();
            const read =
              "e.className.includes('p-6') + getComputedStyle(e).padding + getComputedStyle(e).color";
            const seen = await watch(t, "#note", read);
            assert.equal(t.src("App.tsx"), first);
            await t.idle();
            await t.page.waitForTimeout(500);
            assert.deepEqual(await seen(), [
              "false24pxrgb(10, 125, 85)",
              "true24pxrgb(10, 125, 85)",
            ]);
            assert.equal(
              await t.home.locator("#note").getAttribute("style"),
              null,
            );
          },
        ],
      ]
    : []),
  [
    "a value of Tailwind's theme is tried on every screen, written and undone",
    themed("--color-soft", "#note", "#0000ff"),
  ],
  [
    "any colour takes the place of one by the app's own name",
    async (t) => {
      await t.pick("#note", 0.9);
      await t.page
        .locator("atom-canvas-inspector")
        .getByLabel("Fill another colour")
        .fill("#0a7d55");
      await t.idle();
      assert(
        t.src("App.tsx").includes('"bg-[#0a7d55]"') &&
          !t.src("App.tsx").includes("bg-soft"),
        t.src("App.tsx"),
      );
    },
  ],
  [
    "a look is written as classes, in cn() too",
    async (t) => {
      await t.pick("#title", 0.05);
      await t.page.evaluate(() => {
        globalThis.editor.look({ color: "var(--color-brand)" });
        globalThis.editor.look({ fontSize: "30px" });
      });
      await t.idle();
      assert(
        t
          .src("App.tsx")
          .includes('className="text-3xl font-semibold text-brand"'),
        t.src("App.tsx"),
      );
      await t.pick("#note", 0.9);
      await t.page.evaluate(() => globalThis.editor.look({ padding: "24px" }));
      await t.idle();
      assert(
        t.src("App.tsx").includes('cn("rounded-md", "bg-soft", "p-6")'),
        t.src("App.tsx"),
      );
      const now = await t.home
        .locator("#note")
        .evaluate((e) => [
          e.getAttribute("style"),
          getComputedStyle(e).padding,
        ]);
      assert.deepEqual(now, [null, "24px"]);
    },
  ],
]);

await browser.close();
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);

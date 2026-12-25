// The canvas's half in an app's page, framed as the board frames it: it
// answers only the page that framed it, with its token, and what it hears
// never runs as code.

import { afterEach, describe, expect, it } from "vitest";
import core from "./core.js?raw";
import drafts from "./drafts.js?raw";
import hand from "./hand.js?raw";
import index from "./index.js?raw";
import picture from "./picture.js?raw";
import react from "./react.js?raw";
import snapshot from "./snapshot.js?raw";
import vite from "./vite.js?raw";

/** All its files as one script: it is run in the frame as it is. */
const HALF = [vite, react, picture, snapshot, drafts, hand, core, index]
  .map((s) => s.replace(/^import .*$/gm, "").replace(/^export /gm, ""))
  // Nothing serves Vite's client here.
  .map((s) => s.replace(/import\(.*\)/, "Promise.reject()"))
  .join("\n");

const TOKEN = "0123456789abcdef";
/** Where the board is: it is answered there only. */
const BOARD = location.origin;

type Said = { atom: string; token: string; type: string; [k: string]: unknown };

/** A frame of `body`, with the page's half in it, as the gateway serves it. */
function frame(body: string) {
  const f = document.createElement("iframe");
  document.body.append(f);
  const win = f.contentWindow as Window & { eval: (code: string) => unknown };
  const doc = f.contentDocument as Document;
  doc.body.innerHTML = body;
  const script = doc.createElement("script");
  script.setAttribute("data-atom-canvas", "");
  script.dataset.token = TOKEN;
  script.dataset.root = "/app/ui/";
  doc.head.append(script);
  // jsdom has no CSS.escape; this is enough for the names here.
  Object.assign(win, {
    CSS: { escape: (s: string) => s.replace(/["\\\][]/g, "\\$&") },
  });
  // A module there; here, a script run in the frame as it is.
  win.eval(`(() => {${HALF}\n})()`);
  const heard: Said[] = [];
  // jsdom's messages say neither who sent them nor from where: they are
  // given here as a browser gives them.
  const hear = (e: MessageEvent) => {
    if (e.data?.atom === "canvas" && e.data.token === TOKEN) heard.push(e.data);
  };
  window.addEventListener("message", hear);
  const from =
    (source: Window, origin: string) =>
    (m: Record<string, unknown>, token = TOKEN) =>
      win.dispatchEvent(
        new (win as unknown as typeof globalThis).MessageEvent("message", {
          data: { atom: "canvas", token, ...m },
          origin,
          source,
        }),
      );
  const tell = from(win.parent, BOARD);
  const next = async (type: string) => {
    for (let i = 0; i < 50; i++) {
      const found = heard.find((m) => m.type === type);
      if (found) return found;
      await new Promise((r) => setTimeout(r, 10));
    }
    return null;
  };
  const end = () => {
    window.removeEventListener("message", hear);
    f.remove();
  };
  return { f, win, doc, heard, tell, from, next, end };
}

const opened: ReturnType<typeof frame>[] = [];
afterEach(async () => {
  // jsdom empties a page as it goes, which would have it drawn on once more.
  for (const f of opened) f.tell({ type: "edit", on: false });
  await new Promise((r) => setTimeout(r, 40));
  for (const f of opened.splice(0)) f.end();
});
function open(body: string) {
  const f = frame(body);
  opened.push(f);
  return f;
}

describe("the canvas's half in a page", () => {
  it("leaves the board a turn of the wheel it has no use for", async () => {
    const f = open('<div id="list" style="overflow-y: auto"><p>One</p></div>');
    f.tell({ type: "hello" });
    await f.next("ready");
    const list = f.doc.querySelector("#list") as HTMLElement;
    // jsdom lays nothing out: a list of 300 in a window of 100.
    f.doc.elementFromPoint = () => list.firstElementChild;
    Object.defineProperties(list, {
      clientHeight: { value: 100 },
      scrollHeight: { value: 300 },
    });
    const turn = (deltaY: number, over: WheelEventInit = {}) => {
      const { WheelEvent } = f.win as unknown as typeof globalThis;
      const e = { deltaY, bubbles: true, cancelable: true, ...over };
      list.dispatchEvent(new WheelEvent("wheel", e));
    };
    turn(50);
    list.scrollTop = 200;
    turn(-50);
    // The page's own, and one that zooms.
    const mine = (e: Event) => e.preventDefault();
    list.addEventListener("wheel", mine);
    turn(50);
    list.removeEventListener("wheel", mine);
    turn(50, { ctrlKey: true });
    turn(60);
    const said = await f.next("unused");
    expect(said).toMatchObject({ dx: 0, dy: 60 });
    expect(f.heard.filter((m) => m.type === "unused")).toHaveLength(1);
  });

  it("answers the board that knows its token, and nobody else", async () => {
    const f = open('<h1 data-at="src/app.tsx:3:4">Hi</h1>');
    f.tell({ type: "hello" }, "wrong");
    expect(await f.next("ready")).toBeNull();
    f.tell({ type: "hello" });
    const ready = await f.next("ready");
    expect(ready).toMatchObject({ token: TOKEN, marks: true, version: 8 });
    const no = { type: "try", key: "x", at: "src/app.tsx:3:4", text: "no" };
    // Not from the page that framed it: its own scripts, say.
    f.from(f.win, BOARD)(no);
    // From the board's window, but another site, after the board spoke.
    f.from(f.win.parent, "http://evil.test")(no);
    await new Promise((r) => setTimeout(r, 50));
    expect(f.doc.querySelector("h1")?.textContent).toBe("Hi");
    expect(f.heard.filter((m) => m.type === "tried")).toEqual([]);
  });

  it("tells how an element looks without the drafts on it", async () => {
    const f = open('<p data-at="a">One</p><img data-at="b" alt="Us">');
    f.tell({ type: "hello" });
    await f.next("ready");
    const change = { kind: "words", text: "Two" };
    f.tell({ type: "drafts", drafts: [{ id: "1", at: "a", change }] });
    f.tell({ type: "snapshot", id: 7, at: "a" });
    expect(await f.next("snapshot")).toMatchObject({
      id: 7,
      snapshot: { tag: "p", attributes: {}, at: "a", children: ["One"] },
    });
    expect(f.doc.querySelector("p")?.textContent).toBe("Two");
    f.tell({ type: "drafts", drafts: [] });
  });

  it("tries values of the theme where the whole page has them, and puts them back", async () => {
    const f = open("<h1>Hi</h1>");
    const css = `:root, [data-theme="light"] { --main: #111; --gap: 4px; }
      @media (max-width: 1px) { :root { --main: #222; } }
      .dark { --main: #333; }`;
    f.doc.head.insertAdjacentHTML("beforeend", `<style>${css}</style>`);
    const says = () => {
      const [root, media, dark] = f.doc.styleSheets[0]
        .cssRules as unknown as CSSStyleRule[];
      const small = (media as unknown as CSSMediaRule).cssRules[0];
      return [root, small as CSSStyleRule, dark].map((r) =>
        r.style.getPropertyValue("--main"),
      );
    };
    f.tell({ type: "hello" });
    await f.next("ready");
    f.tell({ type: "theme", values: { "--main": "red", "--gone": "1px" } });
    f.tell({ type: "theme", values: { "--main": "blue", "--gap": "8px" } });
    expect(says()).toEqual(["blue", "#222", "#333"]);
    const gap = () =>
      (f.doc.styleSheets[0].cssRules[0] as CSSStyleRule).style
        .getPropertyValue("--gap")
        .trim();
    expect(gap()).toBe("8px");
    // What is in the source now stays; the rest goes back.
    f.tell({ type: "themed", names: ["--gap"] });
    f.tell({ type: "theme", values: {} });
    expect(says()).toEqual(["#111", "#222", "#333"]);
    expect(gap()).toBe("8px");
  });

  it("tries a change, says so, and puts it back", async () => {
    const f = open(
      '<main><h1 data-at="src/app.tsx:3:4" class="big">Hi</h1></main>',
    );
    f.tell({ type: "hello" });
    await f.next("ready");
    f.tell({
      type: "try",
      key: "a",
      at: "src/app.tsx:3:4",
      text: "Hello",
      classes: "big red",
    });
    expect(await f.next("tried")).toMatchObject({ key: "a", ok: true });
    const h1 = f.doc.querySelector("h1") as HTMLElement;
    expect([h1.textContent, h1.className]).toEqual(["Hello", "big red"]);
    f.tell({ type: "try", key: "b", at: "src/gone.tsx:1:0" });
    await new Promise((r) => setTimeout(r, 30));
    expect(f.heard.find((m) => m.key === "b")).toMatchObject({ ok: false });
    f.tell({ type: "untry" });
    await new Promise((r) => setTimeout(r, 30));
    expect([h1.textContent, h1.className]).toEqual(["Hi", "big"]);
  });

  it("takes text as text, never as markup", async () => {
    const f = open('<p data-at="src/a.tsx:1:0">x</p>');
    f.tell({ type: "hello" });
    await f.next("ready");
    f.tell({
      type: "try",
      key: "a",
      at: "src/a.tsx:1:0",
      text: '<img src=x onerror="parent.hit=1">',
    });
    await f.next("tried");
    const p = f.doc.querySelector("p") as HTMLElement;
    expect(p.children).toHaveLength(0);
    expect(p.textContent).toBe('<img src=x onerror="parent.hit=1">');
  });

  it("finds an element by a selector that a mark-less page still has", async () => {
    const f = open(
      '<form data-screen="new-order"><input data-field="total"><button data-action="save">Save</button></form>',
    );
    f.tell({ type: "hello" });
    expect(await f.next("ready")).toMatchObject({ marks: false });
    f.tell({
      type: "try",
      key: "s",
      selector: 'button[data-action="save"]',
      text: "Keep",
    });
    expect(await f.next("tried")).toMatchObject({ ok: true });
    expect(f.doc.querySelector("button")?.textContent).toBe("Keep");
  });

  it("tells what is picked, and keeps the click from the app while picking", async () => {
    const f = open(
      '<div data-screen="orders"><button id="go" data-at="src/o.tsx:9:2">Go</button></div>',
    );
    let clicked = 0;
    f.doc.getElementById("go")?.addEventListener("click", () => clicked++);
    f.tell({ type: "hello" });
    await f.next("ready");
    f.tell({ type: "pick", on: true });
    await new Promise((r) => setTimeout(r, 20));
    (f.doc.getElementById("go") as HTMLElement).click();
    const picked = await f.next("picked");
    expect(picked?.element).toMatchObject({
      at: "src/o.tsx:9:2",
      exact: true,
      tag: "button",
      text: "Go",
      screen: "orders",
      selector: "#go",
    });
    expect(clicked).toBe(0);
    f.tell({ type: "pick", on: false });
    await new Promise((r) => setTimeout(r, 20));
    (f.doc.getElementById("go") as HTMLElement).click();
    expect(clicked).toBe(1);
  });

  it("marks what React makes with where it was written, from the UI's folder", () => {
    const f = open("");
    const runtime = {
      jsxDEV: (type: string, props: Record<string, unknown>) => ({
        type,
        props,
      }),
    };
    const marks = (
      f.win as unknown as {
        __atomCanvasMarks: (r: typeof runtime) => typeof runtime;
      }
    ).__atomCanvasMarks;
    const made = marks(runtime).jsxDEV as unknown as (...a: unknown[]) => {
      props: Record<string, unknown>;
    };
    const source = {
      fileName: "/app/ui/src/app.tsx",
      lineNumber: 4,
      columnNumber: 7,
    };
    expect(made("h1", { id: "t" }, null, false, source).props).toEqual({
      id: "t",
      "data-at": "src/app.tsx:4:6",
    });
    // What is marked already is left as it is. A component's props are its
    // own: its place is kept beside them.
    expect(made(() => null, {}, null, false, source).props).toEqual({});
    expect(made("p", { "data-at": "x" }, null, false, source).props).toEqual({
      "data-at": "x",
    });
    // Which text of the file it is, is no part of where it is.
    expect(
      made("i", {}, null, false, {
        ...source,
        fileName: `${source.fileName}?v=9-ab`,
      }).props,
    ).toEqual({ "data-at": "src/app.tsx:4:6" });
    // Marked once, however often it is given the runtime.
    expect(marks(runtime).jsxDEV).toBe(made);
  });

  /** An element made by React, and the components it was written in. */
  const drawn = (f: ReturnType<typeof frame>) => {
    const marks = (
      f.win as unknown as {
        __atomCanvasMarks: (r: object) => {
          jsxDEV: (...a: unknown[]) => { props: object };
        };
      }
    ).__atomCanvasMarks;
    const { jsxDEV } = marks({
      jsxDEV: (type: unknown, props: object) => ({ type, props }),
    });
    function Head() {}
    const { props } = jsxDEV(Head, { title: "Hi" }, null, false, {
      fileName: "/app/ui/src/app.tsx?v=9-ab",
      lineNumber: 8,
      columnNumber: 5,
    });
    return { type: Head, memoizedProps: props, _debugOwner: null };
  };
  const pick = async (f: ReturnType<typeof frame>) => {
    f.tell({ type: "hello" });
    await f.next("ready");
    f.tell({ type: "edit", on: true, zoom: 1 });
    f.tell({ type: "find", at: "src/kit.tsx:3:4" });
    return (await f.next("selected"))?.element as {
      marks: {
        at: string;
        version?: string;
        name: string;
        whole: boolean;
        passes?: boolean;
      }[];
      words: string;
    };
  };

  it("tells the components an element was drawn by, where React says", async () => {
    const f = open('<header><h1 data-at="src/kit.tsx:3:4">Hi</h1></header>');
    Object.assign(f.doc.querySelector("h1") as object, {
      __reactFiber$x: { type: "h1", memoizedProps: {}, _debugOwner: drawn(f) },
    });
    const { marks, words } = await pick(f);
    expect(words).toBe("Hi");
    expect(marks.map((m) => m.version)).toEqual([undefined, "9-ab"]);
    expect(marks.map((m) => [m.name, m.at])).toEqual([
      ["h1", "src/kit.tsx:3:4"],
      ["Head", "src/app.tsx:8:4"],
    ]);
  });

  it("tells whether a component hands on the props it does not know", async () => {
    const names = {
      yes: ({ to, ...rest }: Record<string, string>) => ({ to, ...rest }),
      all: (props: object) => ({ ...props }),
      no: ({ name }: { name: string }) => ({ name }),
      drops: ({ a, ...rest }: Record<string, string>) => [a, rest.b],
    };
    const got: Record<string, unknown> = {};
    for (const [name, type] of Object.entries(names)) {
      const f = open('<h1 data-at="src/kit.tsx:3:4">Hi</h1>');
      const owner = Object.assign(drawn(f), { type: { render: type } });
      Object.assign(f.doc.querySelector("h1") as object, {
        __reactFiber$x: { type: "h1", memoizedProps: {}, _debugOwner: owner },
      });
      got[name] = (await pick(f)).marks[1].passes;
    }
    expect(got).toEqual({ yes: true, all: true, no: false, drops: false });
  });

  it("tells the element's own place where React says nothing", async () => {
    const f = open('<header><h1 data-at="src/kit.tsx:3:4">Hi</h1></header>');
    const { marks } = await pick(f);
    expect(marks.map((m) => m.at)).toEqual(["src/kit.tsx:3:4"]);
  });
});

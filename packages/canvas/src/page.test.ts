// The canvas's half in an app's page, framed as the board frames it: it
// answers only the page that framed it, with its token, and what it hears
// never runs as code.

import { afterEach, describe, expect, it } from "vitest";
import page from "./page.js?raw";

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
  win.eval(page.replace("import.meta.url", "location.href"));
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

const opened: { end: () => void }[] = [];
afterEach(() => {
  for (const f of opened.splice(0)) f.end();
});
function open(body: string) {
  const f = frame(body);
  opened.push(f);
  return f;
}

describe("the canvas's half in a page", () => {
  it("answers the board that knows its token, and nobody else", async () => {
    const f = open('<h1 data-at="src/app.tsx:3:4">Hi</h1>');
    f.tell({ type: "hello" }, "wrong");
    expect(await f.next("ready")).toBeNull();
    f.tell({ type: "hello" });
    const ready = await f.next("ready");
    expect(ready).toMatchObject({ token: TOKEN, marks: true, version: 1 });
    const no = { type: "try", key: "x", at: "src/app.tsx:3:4", text: "no" };
    // Not from the page that framed it: its own scripts, say.
    f.from(f.win, BOARD)(no);
    // From the board's window, but another site, after the board spoke.
    f.from(f.win.parent, "http://evil.test")(no);
    await new Promise((r) => setTimeout(r, 50));
    expect(f.doc.querySelector("h1")?.textContent).toBe("Hi");
    expect(f.heard.filter((m) => m.type === "tried")).toEqual([]);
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
    // Components, and what is marked already, are left as they are.
    expect(made(() => null, {}, null, false, source).props).toEqual({});
    expect(made("p", { "data-at": "x" }, null, false, source).props).toEqual({
      "data-at": "x",
    });
    // Marked once, however often it is given the runtime.
    expect(marks(runtime).jsxDEV).toBe(made);
  });
});

// Changes made by hand, one after another, on a board that only says what a
// page would: what is written, in what order, and what is not.

import { afterEach, describe, expect, it } from "vitest";
import type { AtomCanvas, Element } from "./board";
import { Editor, type Options } from "./editor";
import { type Files, JsxSource, Stale } from "./jsx/source";

const FILE = `export const A = () => (
  <main>
    <h1>One</h1>
    <p>Two</p>
  </main>
);
`;

class Page extends EventTarget {
  mode = "edit";
  selected = "home";
  said: { type: string; at?: string | null }[] = [];
  /** Whether it shows what is written at once. */
  quick = true;
  tell(type: string, detail: object) {
    this.dispatchEvent(
      new CustomEvent(type, { detail: { key: "home", ...detail } }),
    );
  }
  say(m: { type: string }) {
    this.said.push(m);
    if (m.type === "written" && this.quick)
      queueMicrotask(() => this.tell("settled", {}));
  }
}

const element = (at: string, name: string, words: string, ref = 1) =>
  ({
    ref,
    at,
    marks: [{ at, name, whole: true }],
    selector: name,
    name,
    words,
    layers: [],
  }) as unknown as Element;

const open: Editor[] = [];
afterEach(() => {
  for (const e of open.splice(0)) e.close();
});

function start(over: Partial<Files & Options> = {}) {
  let text = FILE;
  const past: string[] = [];
  const future: string[] = [];
  const kept = () => ({
    file: "src/a.tsx",
    undoable: past.length,
    redoable: future.length,
  });
  const step = (from: string[], to: string[]) => async () => {
    to.push(text);
    text = from.pop() as string;
    return kept();
  };
  const page = new Page();
  const source = new JsxSource(
    {
      read: async () => ({ text }),
      write: async ({ before, after }) => {
        if (before !== text) throw new Stale("it changed");
        past.push(text);
        future.length = 0;
        text = after;
        return kept();
      },
      undo: step(past, future),
      redo: step(future, past),
      ...over,
    },
    "style",
  );
  const editor = new Editor(page as unknown as AtomCanvas, source, {
    ask: over.ask,
  });
  open.push(editor);
  return {
    page,
    editor,
    now: () => text,
    be: (to: string) => {
      text = to;
    },
    pick: async (e: Element) => {
      page.tell("selected", { element: e });
      for (let i = 0; i < 100 && !editor.state.can; i++)
        await new Promise((r) => setTimeout(r, 5));
    },
  };
}

const H1 = () => element("src/a.tsx:3:4", "h1", "One");
const P = () => element("src/a.tsx:4:4", "p", "Two", 2);

describe("the editor", () => {
  it("writes what was asked for in a row, each on what the last one left", async () => {
    const t = start();
    await t.pick(H1());
    t.editor.words("Uno");
    t.editor.look({ padding: "4px" });
    t.editor.duplicate();
    expect(t.editor.state.busy).toBe(true);
    await t.editor.idle();
    const h1 = "    <h1 style={{ padding: 4 }}>Uno</h1>\n";
    expect(t.now()).toBe(FILE.replace("    <h1>One</h1>\n", h1 + h1));
    expect(t.editor.state).toMatchObject({ busy: false, undoable: 3 });
  });

  it("writes to an element picked while the page was behind, where it is now", async () => {
    const t = start();
    await t.pick(H1());
    t.page.quick = false;
    t.editor.duplicate();
    while (!t.page.said.some((m) => m.type === "written"))
      await new Promise((r) => setTimeout(r, 5));
    // The page still has it where it was before the copy.
    t.page.tell("selected", { element: P() });
    t.editor.look({ padding: "4px" });
    t.page.quick = true;
    const now = { ...P(), marks: [{ ...P().marks[0], at: "src/a.tsx:5:4" }] };
    t.page.tell("selected", { element: now });
    t.page.tell("settled", {});
    await t.editor.idle();
    expect(t.now()).toBe(
      FILE.replace("<h1>One</h1>", "<h1>One</h1>\n    <h1>One</h1>").replace(
        "<p>",
        "<p style={{ padding: 4 }}>",
      ),
    );
  });

  it("goes on when the file changed elsewhere, and not when the element did", async () => {
    const t = start();
    await t.pick(H1());
    t.be(FILE.replace("Two", "By an agent"));
    t.editor.words("Uno");
    await t.editor.idle();
    expect(t.now()).toContain("Uno");
    expect(t.now()).toContain("By an agent");

    t.be(FILE.replace("<h1>One", "<h1>Else"));
    t.editor.words("Mine");
    await t.editor.idle();
    expect(t.now()).toContain("Else");
    expect(t.editor.state.refused?.why).toMatch(/changed since it was picked/);
    // What was tried on the page is taken back.
    expect(t.page.said.at(-1)?.type).toBe("untry");
  });

  it("reads again and tries once more when it lost to another write", async () => {
    let lost = 0;
    const t = start();
    const host = start({
      read: async () => ({ text: t.now() }),
      write: async ({ after }) => {
        if (!lost++) throw new Stale("it changed");
        t.be(after);
        return { file: "src/a.tsx", undoable: 1, redoable: 0 };
      },
    });
    await host.pick(H1());
    host.editor.words("Uno");
    await host.editor.idle();
    expect([lost, t.now()]).toEqual([2, FILE.replace("One", "Uno")]);
  });

  it("undoes and does again, and has the page pick what it was", async () => {
    const t = start();
    await t.pick(H1());
    t.editor.remove();
    await t.editor.idle();
    const written = () => t.page.said.filter((m) => m.type === "written");
    expect(written().at(-1)?.at).toBeNull();
    t.editor.undo();
    await t.editor.idle();
    expect(t.now()).toBe(FILE);
    expect(written().at(-1)?.at).toBe("src/a.tsx:3:4");
    expect(t.editor.state).toMatchObject({ undoable: 0, redoable: 1 });
    t.editor.redo();
    await t.editor.idle();
    expect(t.now()).not.toContain("One");
  });

  it("asks an agent for what it cannot write", async () => {
    const asked: string[] = [];
    const t = start({
      ask: (_, e, wish, now) => asked.push(`${e.name}: ${wish} (${now})`),
    });
    t.be(FILE.replace("<p>Two</p>", "{[1].map((i) => <p key={i}>Two</p>)}"));
    await t.pick(element("src/a.tsx:4:20", "p", "Two"));
    expect(t.editor.state.can?.remove).toMatch(/row of a list/);
    t.editor.remove();
    await t.editor.idle();
    expect(t.editor.state.refused?.wish).toBe("remove it");
    t.editor.ask();
    expect(asked).toEqual(["p: Remove it (true)"]);
    expect(t.editor.state.refused).toBeNull();
  });
});

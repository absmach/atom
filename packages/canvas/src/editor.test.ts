// Changes made by hand, one after another, on a board that only says what a
// page would: what is written, in what order, and what is not.

import { afterEach, describe, expect, it } from "vitest";
import type { AtomCanvas, Element } from "./board";
import { Editor, type Options } from "./editor";
import { versionOf } from "./jsx/edit.js";
import { Later } from "./jsx/later";
import { type Files, JsxSource, Stale } from "./jsx/source";
import type { Draft } from "./protocol";
import type { Source } from "./source";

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
  theme: Record<string, string> = {};
  drafts: Draft[] = [];
  themed(names: string[]) {
    for (const name of names) delete this.theme[name];
  }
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

/** One that a page shows; `of` is the file's text that it was drawn from, if
 * the page tells. */
const element = (
  at: string,
  name: string,
  words: string,
  ref = 1,
  of?: string,
) =>
  ({
    ref,
    at,
    marks: [
      { at, name, whole: true, version: of === undefined ? of : versionOf(of) },
    ],
    selector: name,
    name,
    words,
    layers: [],
  }) as unknown as Element;

const open: Editor[] = [];
afterEach(() => {
  for (const e of open.splice(0)) e.close();
});

function start(over: Partial<Files & Options> = {}, Kind = JsxSource) {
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
  const source: Source = new Kind(
    {
      read: async () => ({ text }),
      write: async (changes) => {
        if (changes[0].before !== text) throw new Stale("it changed");
        past.push(...changes.map((c) => c.before));
        future.length = 0;
        text = changes[changes.length - 1].after;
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
    pause: over.pause,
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

const H1 = () => element("src/a.tsx:3:4", "h1", "One", 1, FILE);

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
    t.page.tell("selected", {
      element: element("src/a.tsx:4:4", "p", "Two", 2, FILE),
    });
    t.editor.look({ padding: "4px" });
    t.page.quick = true;
    t.page.tell("selected", {
      element: element("src/a.tsx:5:4", "p", "Two", 2, t.now()),
    });
    t.page.tell("settled", {});
    await t.editor.idle();
    expect(t.now()).toBe(
      FILE.replace("<h1>One</h1>", "<h1>One</h1>\n    <h1>One</h1>").replace(
        "<p>",
        "<p style={{ padding: 4 }}>",
      ),
    );
  });

  it("writes what waits once nothing is done for a while, or an agent is asked", async () => {
    const asked: string[] = [];
    const t = start(
      { pause: 60, ask: (_, __, wish) => asked.push(`${wish}: ${t.now()}`) },
      Later as unknown as typeof JsxSource,
    );
    const writes = () => t.page.said.filter((m) => m.type === "written").length;
    const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
    await t.pick(H1());
    t.editor.words("Uno");
    await t.editor.idle();
    await wait(40);
    t.editor.look({ padding: "4px" });
    await t.editor.idle();
    expect(t.page.drafts.map((d) => d.change.kind)).toEqual(["words", "look"]);
    expect(t.now()).toBe(FILE);
    expect(t.editor.state).toMatchObject({ unsaved: true, undoable: 2 });
    // Typing is not done yet.
    t.page.tell("typing", { on: true });
    await wait(120);
    expect(t.now()).toBe(FILE);
    t.page.tell("typing", { on: false });
    await wait(120);
    const h1 = "<h1 style={{ padding: 4 }}>Uno</h1>";
    expect(t.now()).toBe(FILE.replace("<h1>One</h1>", h1));
    expect(t.page.drafts).toEqual([]);
    expect(t.editor.state).toMatchObject({ unsaved: false, undoable: 2 });
    expect(writes()).toBe(3);

    // The agent reads the file: it has all of it first.
    await t.pick(element("src/a.tsx:3:4", "h1", "Uno", 1, t.now()));
    t.editor.remove();
    await t.editor.idle();
    await t.pick(
      element("src/a.tsx:4:4", "p", "Two", 2, FILE.replace("<h1>One</h1>", h1)),
    );
    await t.editor.ask("larger");
    expect(asked).toEqual([
      `Larger: ${FILE.replace("    <h1>One</h1>\n", "")}`,
    ]);

    // Closed, as by going to another page, nothing is lost.
    await t.pick(element("src/a.tsx:3:4", "p", "Two", 3, t.now()));
    t.editor.words("Due");
    await t.editor.idle();
    t.editor.close();
    await wait(20);
    expect(t.now()).toContain("<p>Due</p>");
  });

  it("changes the theme among the other changes, and undoes each in turn", async () => {
    const asked: object[] = [];
    let steps = 0;
    const kept = () => ({
      file: "src/theme.css",
      undoable: ++steps,
      redoable: 0,
    });
    const t = start({
      theme: async (values) => {
        if (values["--main"] === "no") throw new Error("not a value");
        asked.push(values);
        return kept();
      },
      undo: async () => kept(),
      redo: async () => kept(),
    });
    t.page.tell("ready", { colours: { "--main": "#111", "--line": "#eee" } });
    await t.pick(H1());
    t.editor.words("Uno");
    const [was, blue] = [{ "--main": "#111" }, { "--main": "#00f" }];
    t.editor.tryTheme({ "--main": "#00e" });
    const done = t.editor.theme(blue, was);
    // Every page shows it before it is written.
    expect(t.page.theme).toEqual(blue);
    await done;
    expect(asked).toEqual([blue]);
    expect(t.page.theme).toEqual({});
    expect(t.editor.state).toMatchObject({
      colours: { "--main": "#00f", "--line": "#eee" },
      said: "Changed the theme in src/theme.css",
    });
    expect(t.editor.state.element?.name).toBe("h1");

    // Taken back, no page is waited for: none has an element of it.
    const said = t.page.said.length;
    t.editor.undo();
    await t.editor.idle();
    expect(t.editor.state.colours["--main"]).toBe("#111");
    expect(t.page.said).toHaveLength(said);
    t.editor.redo();
    await t.editor.idle();
    expect(t.editor.state.colours["--main"]).toBe("#00f");
    t.editor.undo();
    t.editor.undo();
    await t.editor.idle();
    // The words are the element's: its page is told.
    expect(t.page.said.at(-1)).toMatchObject({ type: "written" });

    // What cannot be written goes from the pages, and nothing else does.
    t.editor.tryTheme({ "--line": "#ddd" });
    await expect(t.editor.theme({ "--main": "no" }, was)).rejects.toThrow(
      "not a value",
    );
    expect(t.page.theme).toEqual({ "--line": "#ddd" });
    t.editor.tryTheme({ "--line": null });
    expect(t.page.theme).toEqual({});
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

  it("leaves alone what took the element's place before its file was read", async () => {
    const other = FILE.replace("<h1>One", "<h1>Sale");
    const t = start();
    // Picked on a page drawn from FILE, and deleted at once.
    t.page.tell("selected", {
      element: element("src/a.tsx:3:4", "h1", "One", 1, FILE),
    });
    t.editor.remove();
    t.be(other);
    await t.editor.idle();
    expect(t.now()).toBe(other);
    expect(t.editor.state.refused?.why).toMatch(/changed since it was picked/);
    // The page shows it now: picked again, it goes.
    await t.pick(element("src/a.tsx:3:4", "h1", "Sale", 1, other));
    t.editor.remove();
    await t.editor.idle();
    expect(t.now()).toBe(other.replace("    <h1>Sale</h1>\n", ""));
  });

  it("puts nothing by what took the place it was dropped at", async () => {
    const other = FILE.replace("<p>Two</p>", "<footer>Pay</footer>");
    const h1 = () => element("src/a.tsx:3:4", "h1", "One", 1, FILE);
    const drop = (of: string) => ({
      marks: element("src/a.tsx:4:4", "p", "Two", 2, of).marks,
      where: "after",
    });
    const t = start();
    await t.pick(h1());
    t.be(other);
    t.page.tell("dropped", drop(FILE));
    await t.editor.idle();
    expect(t.now()).toBe(other);
    expect(t.editor.state.refused?.why).toMatch(/dropped changed/);
    // Both are what they were, and something else is not.
    t.be(`${FILE}// By an agent.\n`);
    t.page.tell("dropped", drop(FILE));
    await t.editor.idle();
    expect(t.now()).toMatch(/<p>Two<\/p>\n {4}<h1>One<\/h1>/);
  });

  it("follows an element through what was written since the page was drawn", async () => {
    const t = start();
    await t.pick(element("src/a.tsx:3:4", "h1", "One", 1, FILE));
    t.editor.duplicate();
    await t.editor.idle();
    // The page is behind: it tells of the text before the copy.
    await t.pick(element("src/a.tsx:4:4", "p", "Two", 2, FILE));
    t.editor.words("Zwei", "Two");
    await t.editor.idle();
    expect(t.now()).toContain("<p>Zwei</p>");
    expect(t.editor.state.refused).toBeNull();
  });

  it("changes nothing by hand where the page does not tell its text", async () => {
    const t = start();
    const [h1, p] = [
      element("src/a.tsx:3:4", "h1", "One"),
      element("src/a.tsx:4:4", "p", "Two", 2),
    ];
    // Another of the same tag may be there by now: nobody can tell.
    await t.pick(h1);
    expect(t.editor.state.can?.remove).toMatch(/does not say which text/);
    t.editor.remove();
    await t.editor.idle();
    await t.pick(H1());
    t.page.tell("dropped", { marks: p.marks, where: "after" });
    await t.editor.idle();
    expect(t.now()).toBe(FILE);
    expect(t.editor.state.refused?.why).toMatch(/does not say which text/);
  });

  it("keeps what waits for the element it was asked for, whatever takes its place", async () => {
    const other = FILE.replace("<p>Two", "<p>Sale");
    const t = start();
    await t.pick(element("src/a.tsx:4:4", "p", "Two", 2, FILE));
    t.editor.remove();
    // Someone else writes, and the page shows it as the one that is picked.
    t.be(other);
    t.page.tell("selected", {
      element: element("src/a.tsx:4:4", "p", "Sale", 2, other),
    });
    await t.editor.idle();
    expect(t.now()).toBe(other);
    expect(t.editor.state.refused?.why).toMatch(/changed since it was picked/);
  });

  it("goes on with an element whose last change was undone", async () => {
    const t = start();
    await t.pick(element("src/a.tsx:3:4", "h1", "One", 1, FILE));
    t.editor.words("Uno");
    t.editor.look({ gap: "2px" });
    await t.editor.idle();
    t.editor.undo();
    t.editor.undo();
    t.editor.look({ padding: "4px" });
    await t.editor.idle();
    expect(t.editor.state.refused).toBeNull();
    expect(t.now()).toBe(FILE.replace("<h1>", "<h1 style={{ padding: 4 }}>"));
  });

  it("reads again and tries once more when it lost to another write", async () => {
    let lost = 0;
    const t = start();
    const host = start({
      read: async () => ({ text: t.now() }),
      write: async ([{ after }]) => {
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
    await t.pick(element("src/a.tsx:4:20", "p", "Two", 1, t.now()));
    expect(t.editor.state.can?.remove).toMatch(/row of a list/);
    t.editor.remove();
    await t.editor.idle();
    expect(t.editor.state.refused?.wish).toBe("remove it");
    t.editor.ask();
    expect(asked).toEqual(["p: Remove it (true)"]);
    expect(t.editor.state.refused).toBeNull();
  });

  const H1P = (
    nth = 0,
    also = [element("src/a.tsx:4:4", "p", "Two", 2, FILE)],
  ) => ({ element: H1(), also, nth }) as object;

  it("changes all that are picked, as one step to undo", async () => {
    const t = start();
    t.page.tell("selected", H1P());
    t.editor.look({ padding: "4px" });
    await t.editor.idle();
    expect(t.now().match(/padding: 4/g)).toHaveLength(2);
    expect(t.editor.state.undoable).toBe(1);
    t.editor.undo();
    await t.editor.idle();
    expect(t.now()).toBe(FILE);
    t.editor.remove();
    await t.editor.idle();
    expect(t.now()).not.toMatch(/One|Two/);
  });

  it("does to one what is for one, and says so", async () => {
    const t = start();
    t.page.tell("selected", H1P());
    t.editor.group();
    await t.editor.idle();
    expect(t.now()).toBe(FILE);
    expect(t.editor.state.refused?.why).toMatch(/one element at a time/);
  });

  it("writes none of them when one cannot be", async () => {
    const t = start();
    const gone = element("src/a.tsx:9:4", "p", "Two", 2, FILE);
    t.page.tell("selected", H1P(0, [gone]));
    t.editor.remove();
    await t.editor.idle();
    expect(t.now()).toBe(FILE);
    expect(t.editor.state.refused).not.toBeNull();
  });

  it.each([
    ["before", "OneTwoFour"],
    ["after", "FourOneTwo"],
  ] as const)(
    "moves them %s another in the order they have",
    async (where, to) => {
      const t = start();
      const four = FILE.replace("<p>Two</p>", "<p>Two</p>\n    <b>Four</b>");
      t.be(four);
      const at = (n: number, name: string) =>
        element(`src/a.tsx:${n}:4`, name, "", n, four);
      // The one picked first is the later of the two.
      t.page.tell("selected", {
        element: at(4, "p"),
        also: [at(3, "h1")],
        nth: 1,
      });
      t.page.tell("dropped", { marks: at(5, "b").marks, where });
      await t.editor.idle();
      expect(t.now().replace(/<[^>]*>|\s/g, "")).toContain(to);
    },
  );

  it("leaves what an agent is asked to a host that has its own field", async () => {
    const page = new Page();
    const told: unknown[] = [];
    const editor = new Editor(page as unknown as AtomCanvas, {} as Source, {
      annotate: (tile, all, wish) => told.push([tile, all.length, wish]),
    });
    open.push(editor);
    page.tell("selected", H1P());
    editor.annotate();
    editor.ask("make it red");
    expect(told).toEqual([
      ["home", 2, undefined],
      ["home", 2, "Make it red"],
    ]);
  });
});

describe("a source that keeps drafts", () => {
  it("has the board show them before it waits for the page", async () => {
    const page = new Page();
    let list: Draft[] = [];
    const kept = () => ({
      file: "the draft",
      undoable: list.length,
      redoable: 0,
      drafts: list,
    });
    const source: Source = {
      learn: async () => ({ can: {} as never, excerpt: null }),
      edit: async ([{ target, intent }]) => {
        const { marks } = target;
        if (intent.kind !== "words") return { refused: "only words" };
        list = [...list, { id: "1", at: marks[0].at, change: intent }];
        return { ...kept(), at: marks[0].at, tried: true, forward: (m) => m };
      },
      left: () => true,
      copy: async () => ({ refused: "not here" }),
      undo: async () => {
        list = [];
        return kept();
      },
      redo: async () => kept(),
    };
    const editor = new Editor(page as unknown as AtomCanvas, source);
    open.push(editor);
    page.tell("selected", { element: element("a", "h1", "One") });
    let shown: Draft[] = [];
    const say = page.say.bind(page);
    page.say = (m) => {
      if (m.type === "written") shown = page.drafts;
      say(m);
    };
    editor.words("Two");
    await editor.idle();
    expect(shown.map((d) => d.at)).toEqual(["a"]);
    editor.undo();
    await editor.idle();
    expect(shown).toEqual([]);
  });
});

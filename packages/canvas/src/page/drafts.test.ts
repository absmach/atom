// Drafts over a page: what they show, what is left when they go, and what a
// framework does to the page meanwhile.

import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Draft, Drafted, Snapshot } from "../protocol";
// @ts-expect-error The page's half is plain JS, with no types.
import { attributes } from "./core.js";
// @ts-expect-error As above.
import { drafts } from "./drafts.js";

const PAGE = `<main data-at="m"><h1 data-at="t">One</h1><p data-at="p" class="a">Two</p><ul data-at="u"><li data-at="r"><b data-at="b">x</b><i data-at="i">y</i></li><li data-at="r"><b data-at="b">z</b><i data-at="i">y</i></li></ul></main>`;
const wordsOf = (el: Element) => {
  const own = [...el.childNodes].filter(
    (n) => n.nodeType === 3 && (n as Text).data.trim(),
  );
  return own.length === 1 ? own[0] : null;
};

let busy = false;
let said: { missing: string[] }[] = [];
let over: ReturnType<typeof drafts>;
const main = () => document.querySelector("main") as HTMLElement;
const one = (at: string) =>
  document.querySelector(`[data-at="${at}"]`) as HTMLElement;
let n = 0;
const draft = (at: string, change: Drafted, id = `d${++n}`): Draft => ({
  id,
  at,
  change,
});
const words = (at: string, was: string, text: string) =>
  draft(at, { kind: "words", was, text });
/** Changes of the page are told a moment after. */
const told = () => new Promise((r) => setTimeout(r));

beforeEach(() => {
  document.body.innerHTML = PAGE;
  busy = false;
  said = [];
  over = drafts({
    ...attributes(),
    wordsOf,
    pictureOf: (el: Element) =>
      el.matches("img, [role=img]")
        ? (el.getAttribute("aria-label") ?? el.getAttribute("alt"))
        : null,
    busy: () => busy,
    say: (_: string, m: { missing: string[] }) => said.push(m),
    changed: () => {},
  });
});
afterEach(() => over.show([]));

describe("drafts over a page", () => {
  const every: Drafted[] = [
    { kind: "words", was: "Two", text: "Three" },
    { kind: "look", look: { padding: "4px", color: "red" } },
    { kind: "classes", classes: "b" },
    { kind: "remove" },
    { kind: "duplicate" },
    { kind: "group" },
    { kind: "insert", where: "after", tag: "h2", classes: "c", text: "New" },
    { kind: "move", to: "t", where: "before" },
    { kind: "move", to: "u", where: "after" },
    { kind: "move", to: "u", where: "inside" },
  ];
  it.each(every)("shows $kind, and leaves nothing of it", (change) => {
    over.show([draft("p", change)]);
    expect(document.body.innerHTML).not.toBe(PAGE);
    over.show([]);
    expect(document.body.innerHTML).toBe(PAGE);
  });

  it("takes all of them back, in any order they lie on each other", () => {
    over.show([
      ...every
        .filter((c) => c.kind !== "words")
        .map((change) => draft("p", change)),
      words("p", "Two", "Three"),
      words("p", "Three", "Four"),
    ]);
    expect(one("p").textContent).toBe("Four");
    over.show([]);
    expect(document.body.innerHTML).toBe(PAGE);
  });

  it("changes each that is written at a place, and only with those words", () => {
    over.show([
      words("b", "x", "X"),
      draft("i", { kind: "move", to: "b", where: "before" }),
    ]);
    expect(
      [...document.querySelectorAll("li")].map((l) => l.textContent),
    ).toEqual(["yX", "yz"]);
  });

  it("lets a later draft change what an earlier one added", () => {
    const made = draft("p", { kind: "duplicate" }, "copy");
    over.show([made, words("#copy", "Two", "Again")]);
    expect(main().textContent).toBe("OneTwoAgainxyzy");
  });

  it("lets a later draft change a part of a copy, and not the original's", () => {
    over.show([
      draft("u", { kind: "duplicate" }, "a"),
      draft("#a/r", { kind: "duplicate" }, "b"),
      words("#a/b", "x", "X"),
      words("#b/#a/b", "z", "Z"),
    ]);
    expect(main().textContent).toBe("OneTwoxyzyXyxyzyZy");
  });

  it("says which have nothing to be shown on", () => {
    over.show([
      words("gone", "a", "b"),
      draft("r", { kind: "move", to: "r", where: "after" }),
      draft("p", {
        kind: "insert",
        where: "after",
        tag: "script",
        classes: "",
        text: "x",
      }),
      words("p", "Two", "Three"),
    ]);
    expect(said.at(-1)?.missing).toHaveLength(3);
  });

  it("is there again when the app draws an element anew", async () => {
    over.show([
      words("t", "One", "1"),
      draft("t", { kind: "move", to: "u", where: "after" }),
    ]);
    main().outerHTML = PAGE;
    await told();
    expect(main().textContent).toBe("Twoxyzy1");
    over.show([]);
    expect(document.body.innerHTML).toBe(PAGE);
  });

  it("waits for a hand that is on the page", async () => {
    over.show([words("t", "One", "1")]);
    busy = true;
    main().outerHTML = PAGE;
    await told();
    expect(one("t").textContent).toBe("One");
    busy = false;
    await new Promise((r) => setTimeout(r, 150));
    expect(one("t").textContent).toBe("1");
  });

  it("keeps what the app wrote since", async () => {
    over.show([words("t", "One", "1")]);
    (one("t").firstChild as Text).data = "Fresh";
    await told();
    over.show([]);
    expect(one("t").textContent).toBe("Fresh");
  });

  it("lets a framework take out, and add before, what a draft moved", async () => {
    const [ul, p, t] = ["u", "p", "t"].map(one);
    over.show([
      draft("p", { kind: "group" }),
      draft("p", { kind: "move", to: "u", where: "inside" }),
    ]);
    expect(p.parentNode).toBe(ul);
    const fresh = document.createElement("hr");
    main().insertBefore(fresh, p);
    expect(t.nextSibling).toBe(fresh);
    main().removeChild(p);
    await told();
    over.show([]);
    expect(main().innerHTML).toBe(
      PAGE.slice(18, -7).replace(/<p.*<\/p>/, "<hr>"),
    );
  });
});

describe("a copy of what is on another page", () => {
  const CARD: Snapshot = {
    tag: "div",
    attributes: { class: "card" },
    at: "c",
    children: [
      { tag: "h2", attributes: {}, at: "ct", children: ["Card"] },
      { tag: "p", attributes: {}, at: "cp", children: ["Text"] },
    ],
  };
  const paste = (at: string, of: string, id: string) =>
    draft(at, { kind: "paste", of, root: "c", snapshot: CARD }, id);
  /** Without what stands where a draft took an element from. */
  const card = () =>
    document.querySelector(".card")?.outerHTML.replaceAll("<!---->", "");

  it("is put after an element, with a place of its own and of its parts", () => {
    const list = [paste("p", "c", "x"), words("#x/ct", "Card", "Mine")];
    over.show(list);
    expect(one("p").nextElementSibling?.outerHTML).toBe(
      '<div class="card" data-at="#x"><h2 data-at="#x/ct">Mine</h2><p data-at="#x/cp">Text</p></div>',
    );
    over.show([]);
    expect(document.body.innerHTML).toBe(PAGE);
  });

  it("is of a part of it as well", () => {
    over.show([paste("p", "ct", "x")]);
    expect(one("p").nextElementSibling?.outerHTML).toBe(
      '<h2 data-at="#x">Card</h2>',
    );
  });

  it("has what was done to the original before, and not after", () => {
    over.show([
      words("ct", "Card", "Before"),
      draft("cp", { kind: "move", to: "ct", where: "before" }),
      draft("ct", { kind: "group" }, "g"),
      draft("cp", { kind: "duplicate" }, "d"),
      paste("p", "c", "x"),
      words("ct", "Before", "After"),
    ]);
    expect(card()).toBe(
      '<div class="card" data-at="#x"><p data-at="#x/cp">Text</p><p data-at="#x/#d">Text</p><div data-at="#x/#g"><h2 data-at="#x/ct">Before</h2></div></div>',
    );
  });

  it("is the same when the drafts under it are taken off and put on again", async () => {
    const list = [
      draft("cp", { kind: "move", to: "ct", where: "before" }),
      draft("ct", { kind: "group" }, "g"),
      paste("p", "c", "x"),
    ];
    over.show(list);
    const was = card();
    main().outerHTML = PAGE;
    await told();
    expect(card()).toBe(was);
    over.show([]);
    over.show(list.slice(2));
    expect(card()).toBe(
      '<div class="card" data-at="#x"><h2 data-at="#x/ct">Card</h2><p data-at="#x/cp">Text</p></div>',
    );
    expect(said.at(-1)?.missing ?? []).toEqual([]);
  });

  it("can be copied from again, where the page has only the copy", () => {
    over.show([paste("p", "c", "x")]);
    const was = document.body.innerHTML;
    expect(over.snapshot("c")).toEqual(CARD);
    expect(document.body.innerHTML).toBe(was);
  });

  it("says when there is nothing to copy", () => {
    over.show([paste("p", "gone", "x")]);
    expect(said.at(-1)?.missing).toEqual(["x"]);
  });

  it("runs and loads nothing but pictures, whatever the host kept", () => {
    const evil = {
      ...CARD,
      attributes: { onclick: "x()", class: "card", style: "color: red" },
      children: [
        { tag: "script", attributes: {}, children: ["x()"] },
        { tag: "iframe", attributes: { src: "/a" }, children: [] },
        {
          tag: "a",
          attributes: { href: "javascript:x()", style: "background: URL(/a)" },
          children: ["Go"],
        },
        { tag: "a", attributes: { href: "https://" }, children: ["Nowhere"] },
        { tag: "img", attributes: { src: "/a.png", onerror: "x()" } },
      ],
    } as Snapshot;
    over.show([
      draft("p", { kind: "paste", of: "c", root: "c", snapshot: evil }, "x"),
    ]);
    expect(card()).toBe(
      '<div class="card" style="color: red" data-at="#x"><a>Go</a><a>Nowhere</a><img src="/a.png"></div>',
    );
  });
});

describe("how an element looks, for a copy", () => {
  it("is told without the drafts, which stay on the page", () => {
    over.show([
      words("p", "Two", "Three"),
      draft("p", { kind: "group" }),
      words("b", "x", "X"),
    ]);
    const was = document.body.innerHTML;
    expect(over.snapshot("p")).toEqual({
      tag: "p",
      attributes: { class: "a" },
      at: "p",
      children: ["Two"],
    });
    expect(document.body.innerHTML).toBe(was);
    expect(over.snapshot("gone")).toBe(null);
  });

  it("leaves out what is no address, and what would run", () => {
    one("p").innerHTML =
      '<a href="https://" onclick="x()">A</a><script>x()</script><a href="/b?c#d">B</a><svg viewBox="0 0 1 1"><path d="M0 0"></path></svg>';
    expect(over.snapshot("p")?.children).toEqual([
      { tag: "a", attributes: {}, children: ["A"] },
      { tag: "a", attributes: { href: "/b?c#d" }, children: ["B"] },
      {
        tag: "svg",
        attributes: { viewBox: "0 0 1 1" },
        children: [{ tag: "path", attributes: { d: "M0 0" }, children: [] }],
      },
    ]);
  });
});

describe("another picture", () => {
  const PICTURES =
    '<main><img data-at="i" src="/a.png" srcset="/a2.png 2x" alt="A"><img data-at="i" src="/b.png" alt="B"><div data-at="d" role="img" aria-label="C"></div></main>';
  const picture = (at: string, src: string, label?: string) =>
    draft(at, { kind: "picture", src, label });
  beforeEach(() => {
    document.body.innerHTML = PICTURES;
  });

  it("is of the one that is called so", () => {
    over.show([picture("i", "/new.png", "A")]);
    expect(
      [...document.images].map((i) => [i.getAttribute("src"), i.srcset]),
    ).toEqual([
      ["/new.png", ""],
      ["/b.png", ""],
    ]);
    over.show([]);
    expect(document.images[0].srcset).toBe("/a2.png 2x");
    expect(document.images[0].getAttribute("src")).toBe("/a.png");
  });

  it("lies over what stands for one", () => {
    over.show([picture("d", "/new.png")]);
    expect(one("d").querySelector("img")?.getAttribute("src")).toBe("/new.png");
    over.show([]);
    expect(document.body.innerHTML).toBe(PICTURES);
  });

  it("is not at an address that would run", () => {
    over.show([picture("i", "javascript:x()")]);
    expect(said.at(-1)?.missing).toHaveLength(1);
  });
});

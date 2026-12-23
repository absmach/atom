// Drafts over a page: what they show, what is left when they go, and what a
// framework does to the page meanwhile.

import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Draft, Drafted } from "../protocol";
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

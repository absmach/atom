// The board: where it looks, how many pages it keeps live, and what it
// takes from them.

import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { VERSION } from "./protocol";

/** jsdom lays nothing out: each board is told its size as a browser would. */
const sized = new Set<() => void>();
beforeAll(async () => {
  class Sizes {
    constructor(
      private tell: (e: { contentRect: DOMRectReadOnly }[]) => void,
    ) {}
    observe() {
      const tell = () =>
        this.tell([
          { contentRect: { width: 1600, height: 1000 } as DOMRectReadOnly },
        ]);
      sized.add(tell);
      tell();
    }
    disconnect() {}
  }
  Object.assign(globalThis, { ResizeObserver: Sizes });
  // Moving the board is told at once, as for people who asked for less motion.
  Object.assign(window, {
    matchMedia: () => ({
      matches: true,
      addEventListener() {},
      removeEventListener() {},
    }),
  });
  await import("./board");
});

afterEach(() => {
  document.body.innerHTML = "";
  sized.clear();
});

const frames = (n = 3) =>
  new Promise<void>((done) => {
    const step = (left: number) =>
      left ? requestAnimationFrame(() => step(left - 1)) : done();
    step(n);
  });
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

function board(n: number, src = (i: number) => `http://127.0.0.1:4100/s${i}`) {
  const b = document.createElement("atom-canvas");
  b.token = "t0k3n";
  document.body.append(b);
  b.tiles = Array.from({ length: n }, (_, i) => ({
    key: `s${i}`,
    title: `Screen ${i}`,
    src: src(i),
  }));
  return b;
}

const live = (b: HTMLElement) => b.shadowRoot?.querySelectorAll("iframe") ?? [];

describe("the board", () => {
  it("shows every screen at first, and goes back to a view seen before", async () => {
    const b = board(9);
    await frames();
    const fitted = b.view;
    expect(fitted.zoom).toBeGreaterThan(0.03);
    expect(fitted.zoom).toBeLessThan(1);
    b.look({ x: 10, y: -20, zoom: 0.5 });
    expect(b.view).toEqual({ x: 10, y: -20, zoom: 0.5 });
    // Nothing that is not a view, and no zoom past what it allows.
    for (const no of [
      { x: Number.NaN, y: 0, zoom: 1 },
      { x: 0, y: 0, zoom: 0 },
      { x: 0, y: Number.POSITIVE_INFINITY, zoom: 1 },
    ]) {
      b.look(no);
      expect(b.view).toEqual({ x: 10, y: -20, zoom: 0.5 });
    }
    b.look({ x: 0, y: 0, zoom: 50 });
    expect(b.view.zoom).toBe(2);
    b.zoomTo(0.001);
    expect(b.zoomLevel).toBe(0.03);
    // What it gives is a copy.
    b.view.zoom = 7;
    expect(b.zoomLevel).toBe(0.03);
  });

  it("keeps no more pages live, nor loading, than it may", async () => {
    const b = board(40);
    b.capacity = 5;
    b.loading = 2;
    b.look({ x: 0, y: 0, zoom: 0.5 });
    await wait(300);
    await frames();
    expect(live(b).length).toBe(2);
    // None that loaded: the next do not begin until one has.
    await wait(300);
    await frames();
    expect(live(b).length).toBe(2);
  });

  it("keeps few live where the others have a picture that still holds", async () => {
    const b = board(9);
    b.loading = 20;
    const all = b.tiles;
    const show = async (some: object) => {
      b.tiles = all.map((t) => ({ ...t, ...some }));
      await wait(300);
      for (const f of live(b)) f.dispatchEvent(new Event("load"));
      await frames();
      return live(b).length;
    };
    const picture = "data:,";
    expect(await show({ picture })).toBe(4);
    expect(await show({ picture, dated: true })).toBe(9);
    // Checked again, their pictures do.
    expect(await show({ picture })).toBe(4);
    expect(await show({ picture: null })).toBe(9);
  });

  it("shows pictures from afar, and live those that have none", async () => {
    const b = board(40);
    b.loading = 20;
    b.tiles = b.tiles.map((t, i) => ({
      ...t,
      picture: i < 5 ? null : "data:,",
      dated: true,
    }));
    b.look({ x: 0, y: 0, zoom: 0.05 });
    await wait(300);
    await frames();
    expect(b.distant).toBe(true);
    expect([...live(b)].map((f) => f.title).sort()).toEqual(
      [0, 1, 2, 3, 4].map((i) => `Screen ${i}`),
    );
    // Told of again, a picture stays the one that is drawn.
    const picture = () =>
      b.shadowRoot?.querySelector('[data-key="s9"] .picture');
    const was = picture();
    b.tiles = b.tiles.map((t) => ({ ...t, alert: "1 problem" }));
    expect(picture()).toBe(was);
  });

  it("asks one live page at a time for its picture, and not while it moves", async () => {
    const b = board(2);
    b.pictures = true;
    b.tiles = b.tiles.map((t) => ({ ...t, version: "1" }));
    const got: unknown[] = [];
    b.addEventListener("pictured", (e) => got.push((e as CustomEvent).detail));
    await wait(300);
    const asked: { key: string; id: number | null }[] = [];
    for (const f of live(b)) {
      const key = f.title === "Screen 0" ? "s0" : "s1";
      Object.defineProperty(f, "contentWindow", {
        value: {
          postMessage: (m: { type: string; id: number | null }) => {
            if (m.type === "picture") asked.push({ key, id: m.id });
          },
        },
      });
      f.dispatchEvent(new Event("load"));
      // Not of a page that is not drawn yet.
      window.dispatchEvent(
        new MessageEvent("message", {
          data: { atom: "canvas", v: VERSION, token: "t0k3n", type: "drawn" },
          source: f.contentWindow,
        }),
      );
    }
    const say = (key: string, id: unknown, picture: string | null) =>
      window.dispatchEvent(
        new MessageEvent("message", {
          data: {
            ...{ atom: "canvas", v: VERSION, token: "t0k3n" },
            ...{ type: "pictured", id, picture },
          },
          source: [...live(b)].find((f) => f.title.endsWith(key.slice(1)))
            ?.contentWindow,
        }),
      );
    await wait(500);
    expect(asked.length).toBe(1);
    const [{ key, id }] = asked;
    b.zoom(1.1);
    await frames(1);
    expect(asked.at(-1)).toEqual({ key, id: null });
    say(key, id, "data:,late");
    expect(got).toEqual([]);
    await wait(900);
    expect(asked.length).toBe(3);
    say(key, asked[2].id, "data:,x");
    expect(got).toEqual([{ key, version: "1", picture: "data:,x" }]);
    b.tiles = b.tiles.map((t) =>
      t.key === key ? { ...t, picture: "data:,x" } : t,
    );
    // The other can give none: it is asked once.
    await wait(500);
    expect(asked.length).toBe(4);
    expect(asked[3].key).not.toBe(key);
    say(asked[3].key, asked[3].id, null);
    await wait(500);
    expect(asked.length).toBe(4);
  });

  it("asks a live page how an element looks, and waits for no other", async () => {
    const b = board(1);
    await wait(300);
    const [f] = live(b);
    const asked: { type: string; id: number; at: string }[] = [];
    Object.defineProperty(f, "contentWindow", {
      value: { postMessage: (m: (typeof asked)[0]) => asked.push(m) },
    });
    const says = (m: object) =>
      window.dispatchEvent(
        new MessageEvent("message", {
          data: { atom: "canvas", v: VERSION, token: "t0k3n", ...m },
          source: f.contentWindow,
        }),
      );
    // One that has not answered yet cannot tell.
    expect(await b.snapshot("a", "s0")).toBe(null);
    f.dispatchEvent(new Event("load"));
    const snapshot = { tag: "p", attributes: {}, children: ["One"] };
    const answer = b.snapshot("a", "s0");
    const { id } = asked.find((m) => m.type === "snapshot") ?? {};
    says({ type: "snapshot", id: 0, snapshot: null });
    says({ type: "snapshot", id, snapshot });
    expect(await answer).toEqual(snapshot);
    expect(await b.snapshot("a", "gone")).toBe(null);
  });

  it("shows a page until the one that takes its place is drawn", async () => {
    const b = board(1);
    await wait(300);
    const old = live(b)[0];
    old.dispatchEvent(new Event("load"));
    const lies = () => !b.shadowRoot?.querySelector(".tile[data-live]");
    const say = (from: HTMLIFrameElement, m: object) =>
      window.dispatchEvent(
        new MessageEvent("message", {
          data: { atom: "canvas", v: VERSION, token: "t0k3n", ...m },
          source: from.contentWindow,
        }),
      );
    // White until then: what the screen has lies over it.
    expect(lies()).toBe(true);
    say(old, { type: "drawn" });
    expect(lies()).toBe(false);
    const stale = { type: "stale", parts: 9, scroll: [0, 40] };
    // Not to another site.
    say(old, { ...stale, path: "//evil.test/" });
    await frames();
    expect([...live(b)]).toEqual([old]);
    say(old, { ...stale, path: "/s0?tab=2" });
    await wait(300);
    // Once, however often the board moves meanwhile.
    b.look({ x: 5, y: 5, zoom: 0.5 });
    await wait(300);
    await frames();
    expect(live(b).length).toBe(2);
    const [next, shown] = live(b);
    expect(shown).toBe(old);
    expect(next.src).toBe("http://127.0.0.1:4100/s0?tab=2");
    const told: unknown[] = [];
    Object.defineProperty(next, "contentWindow", {
      value: { postMessage: (m: unknown) => told.push(m) },
    });
    next.dispatchEvent(new Event("load"));
    expect(told).toContainEqual(
      expect.objectContaining({
        type: "hello",
        behind: { parts: 9, scroll: [0, 40] },
      }),
    );
    const ready: unknown[] = [];
    b.addEventListener("ready", (e) => ready.push((e as CustomEvent).detail));
    say(next, { type: "ready", path: "/s0", marks: true });
    expect(live(b).length).toBe(2);
    expect(ready).toEqual([]);
    say(next, { type: "drawn" });
    expect([...live(b)]).toEqual([next]);
    expect(ready.length).toBe(1);
  });

  it("keeps the picked screen live, wherever the board is", async () => {
    const b = board(40);
    b.capacity = 3;
    b.selected = "s39";
    b.look({ x: 0, y: 0, zoom: 0.5 });
    await wait(300);
    await frames();
    const titles = [...live(b)].map((f) => f.title);
    expect(titles).toContain("Screen 39");
    expect(titles.length).toBeLessThanOrEqual(3);
  });

  it("frames pages in a sandbox, and sends them nothing until they are ready", async () => {
    const b = board(1);
    await wait(300);
    await frames();
    const [f] = live(b);
    expect(f?.getAttribute("sandbox")).toBe(
      "allow-scripts allow-same-origin allow-forms allow-popups",
    );
    let said = 0;
    if (f?.contentWindow) f.contentWindow.postMessage = () => void said++;
    b.say({ type: "pick", on: true }, "s0");
    expect(said).toBe(0);
  });

  /** How far a screen's sides are from the board's: left, top, right, bottom. */
  const around = (b: ReturnType<typeof board>, key: string) => {
    const [width, height] = b.size;
    const at = b.place(key, { x: 0, y: 0, width, height });
    if (!at) throw new Error(key);
    const right = 1600 - at.x - at.width;
    return [at.x, at.y, right, 1000 - at.y - at.height].map(Math.round);
  };

  it("fits one screen snugly, and as wide as it is while most of it is seen", () => {
    const b = board(4);
    // Less of its foot than a quarter is out of view: as wide as the board.
    b.fit("s3");
    expect(around(b, "s3")).toEqual([12, 40, 12, -25]);
    // One lower than the board is seen whole, in its middle.
    b.size = [2400, 800];
    b.fit("s3");
    expect(around(b, "s3")).toEqual([12, 251, 12, 223]);
    // A phone's is as high as the board, but for the title above it.
    b.size = [390, 844];
    b.fit("s3");
    const [left, top, right, bottom] = around(b, "s3");
    expect([top, bottom]).toEqual([40, 12]);
    expect(left).toBe(right);
    // Several are all in view, with more room.
    b.size = [1280, 800];
    b.fit();
    const all = b.tiles.map((t) => around(b, t.key));
    expect(Math.min(...all.flat())).toBeGreaterThanOrEqual(32);
    expect(Math.min(...all.map((a) => a[1] ?? 0))).toBeGreaterThanOrEqual(60);
  });

  it("brings in view what is not of a screen in use, and goes no further", async () => {
    const b = board(4);
    b.mode = "use";
    b.selected = "s0";
    b.fit("s0");
    await wait(300);
    await frames();
    const f = [...live(b)].find((f) => f.title === "Screen 0");
    const turn = (dx: number, dy: number) =>
      window.dispatchEvent(
        new MessageEvent("message", {
          source: f?.contentWindow ?? null,
          data: {
            atom: "canvas",
            token: "t0k3n",
            v: VERSION,
            type: "unused",
            dx,
            dy,
          },
        }),
      );
    const before = around(b, "s0");
    turn(0, 20);
    expect(around(b, "s0")[1]).toBeLessThan(before[1] as number);
    turn(0, 2000);
    expect(around(b, "s0")[3]).toBe(12);
    // Nothing more is hidden there, or at its sides.
    turn(300, 2000);
    expect(around(b, "s0")).toEqual([12, 3, 12, 12]);
    turn(0, -2000);
    expect(around(b, "s0")).toEqual(before);
    // While it is changed the board goes anywhere.
    b.mode = "edit";
    turn(0, -100);
    expect(around(b, "s0")[1]).toBeGreaterThan(before[1] as number);
  });

  it("tells the pages the zoom it came to, however it came there", async () => {
    const b = board(3);
    b.mode = "edit";
    await wait(300);
    const frame = live(b)[0] as HTMLIFrameElement;
    const told: number[] = [];
    Object.defineProperty(frame, "contentWindow", {
      value: {
        postMessage(m: { type: string; zoom?: number }) {
          if (m.type === "edit") told.push(m.zoom ?? 0);
        },
      },
    });
    frame.dispatchEvent(new Event("load"));
    for (const go of [
      () => b.look({ x: 0, y: 0, zoom: 0.5 }),
      () => b.fit("s0"),
      () => b.zoom(0.5),
    ]) {
      told.length = 0;
      go();
      await wait(220);
      expect(told.at(-1)).toBeCloseTo(b.view.zoom);
    }
  });

  it("lets nobody change a screen while it is locked, and goes on as it was", () => {
    const b = board(2);
    b.mode = "edit";
    b.locked = "blur";
    expect(b.mode).toBe("move");
    expect(b.dataset.locked).toBe("blur");
    // What the host asks for meanwhile is for after.
    b.mode = "use";
    expect(b.mode).toBe("move");
    b.locked = "clear";
    expect(b.dataset.locked).toBe("clear");
    b.locked = null;
    expect(b.mode).toBe("use");
    expect(b.dataset.locked).toBeUndefined();
  });

  it("takes nothing from a page that does not know its token, or is not its own", async () => {
    const b = board(1);
    await wait(300);
    await frames();
    const [f] = live(b);
    const picks: unknown[] = [];
    b.addEventListener("pick", (e) => picks.push((e as CustomEvent).detail));
    const send = (data: unknown, source: unknown) =>
      window.dispatchEvent(
        new MessageEvent("message", {
          data,
          origin: "http://127.0.0.1:4100",
          source: source as Window,
        }),
      );
    const element = { at: "src/a.tsx:1:0", tag: "h1" };
    send(
      { atom: "canvas", v: VERSION, token: "wrong", type: "picked", element },
      f?.contentWindow,
    );
    send(
      { atom: "canvas", v: VERSION, token: "t0k3n", type: "picked", element },
      window,
    );
    await frames();
    expect(picks).toEqual([]);
    // Its own page, with the token, is heard.
    send(
      { atom: "canvas", v: VERSION, token: "t0k3n", type: "picked", element },
      f?.contentWindow,
    );
    await frames();
    expect(picks).toEqual([{ key: "s0", element }]);
  });
});

it("says beside a screen's title what is wrong with it, until it is not", () => {
  const b = board(2);
  const head = () => b.shadowRoot?.querySelector('.head[data-key="s0"]');
  const [first, ...rest] = b.tiles;
  b.tiles = [{ ...first, alert: "2 problems" }, ...rest];
  expect(head()?.querySelector(".alert")?.textContent).toBe("2 problems");
  b.tiles = [first, ...rest];
  expect(head()?.querySelector(".alert")).toBeNull();
});

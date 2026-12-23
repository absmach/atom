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

  it("shows a page until the one that takes its place is drawn", async () => {
    const b = board(1);
    await wait(300);
    const old = live(b)[0];
    old.dispatchEvent(new Event("load"));
    const say = (from: HTMLIFrameElement, m: object) =>
      window.dispatchEvent(
        new MessageEvent("message", {
          data: { atom: "canvas", v: VERSION, token: "t0k3n", ...m },
          source: from.contentWindow,
        }),
      );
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

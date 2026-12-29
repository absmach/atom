import { afterEach, beforeEach, expect, test, vi } from "vitest";
import html from "../index.html?raw";

const still = vi.fn(() => ({ matches: false }));
let animated: { of: string; frames: unknown }[] = [];

beforeEach(() => {
  vi.resetModules();
  animated = [];
  vi.stubGlobal("matchMedia", still);
  still.mockReturnValue({ matches: false });
  // jsdom animates nothing.
  Element.prototype.animate = function (this: Element, frames: unknown) {
    animated.push({ of: this.id || this.tagName.toLowerCase(), frames });
    return { finished: Promise.resolve() } as unknown as Animation;
  } as typeof Element.prototype.animate;
  Element.prototype.getAnimations = () => [];
});
afterEach(() => {
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

const page = (begins = "opening", header = '<img id="studio-mark">') => {
  document.documentElement.className = begins;
  document.body.innerHTML = `${header}<div id="splash"><svg></svg><b>Atom Studio</b></div>`;
};
const end = async () => (await import("./splash")).endSplash();
const splash = () => document.getElementById("splash");

test("the logo goes to its place in the header, which shows its own again", async () => {
  page();
  await end();
  expect(animated.map((a) => a.of)).toEqual(["b", "splash", "svg"]);
  expect(splash()).toBeNull();
  expect(document.getElementById("studio-mark")?.style.visibility).toBe("");
});

test("the line is drawn once frames are on time, and the logo waits for it", async () => {
  let time = 0;
  let next: FrameRequestCallback = () => {};
  vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => {
    next = f;
    return 0;
  });
  const frames = async (...after: number[]) => {
    for (const ms of after) {
      time += ms;
      next(time);
      await new Promise((r) => setTimeout(r));
    }
  };
  page();
  let drawn = () => {};
  const finished = new Promise<void>((done) => {
    drawn = done;
  });
  Element.prototype.getAnimations = () => [{ finished }] as never;
  const ended = end();
  const draws = () => splash()?.classList.contains("draw");
  await frames(0, 16, 16, 16, 146, 16, 16, 16);
  expect(draws()).toBe(false);
  await frames(16);
  expect(draws()).toBe(true);
  expect(animated).toEqual([]);
  drawn();
  await ended;
  expect(splash()).toBeNull();
});

test("a machine that is always late is not waited for", async () => {
  let time = 0;
  vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => {
    time += 100;
    setTimeout(() => f(time));
    return 0;
  });
  page();
  await end();
  expect(time).toBe(1100);
  expect(splash()).toBeNull();
});

test("without a header, or with less motion asked for, it fades", async () => {
  page("opening", "");
  await end();
  expect(animated.map((a) => a.of)).toEqual(["splash"]);
  expect(splash()).toBeNull();

  vi.resetModules();
  animated = [];
  still.mockReturnValue({ matches: true });
  page();
  await end();
  expect(animated.map((a) => a.of)).toEqual(["splash"]);
  expect(splash()).toBeNull();
});

test("a page that began without it shows nothing of it", async () => {
  page("");
  await end();
  expect(animated).toEqual([]);
  expect(splash()).toBeNull();
});

test("no script is written into the page, which Studio's server would block", () => {
  const scripts = html.match(/<script[^>]*>/g) ?? [];
  expect(scripts.length).toBe(2);
  for (const s of scripts) expect(s).toContain("src=");
});

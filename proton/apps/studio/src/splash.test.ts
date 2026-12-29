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

test("it waits for the line to be drawn, but not for the turning", async () => {
  page();
  let drawn = () => {};
  const line = {
    effect: { getTiming: () => ({ iterations: 1 }) },
    finished: new Promise<void>((done) => {
      drawn = done;
    }),
  };
  const turning = {
    effect: { getTiming: () => ({ iterations: Infinity }) },
    finished: new Promise(() => {}),
  };
  Element.prototype.getAnimations = () =>
    [line, turning] as unknown as Animation[];
  const ended = end();
  await new Promise((r) => setTimeout(r));
  expect(animated).toEqual([]);
  drawn();
  await ended;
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

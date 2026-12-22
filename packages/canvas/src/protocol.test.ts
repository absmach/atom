import { describe, expect, it } from "vitest";
import page from "./page/core.js?raw";
import { VERSION } from "./protocol";

describe("the canvas protocol", () => {
  it("is spoken in one version by the page and the board", () => {
    // The page's half is injected as it is, without a bundler, so it keeps
    // a copy of the number.
    const said = /const VERSION = (\d+);/.exec(page);
    expect(said?.[1]).toBe(String(VERSION));
  });
});

import { describe, expect, it } from "vitest";
import { prefillFrom } from "./prefill";

const at = (href: string) => prefillFrom(new URL(href) as unknown as Location);

describe("prefillFrom", () => {
  it("fills in the person a development run opened the page for", () => {
    expect(
      at("http://127.0.0.1:4000/console/login?reauth=1#as=Ana%20B&password=x"),
    ).toEqual({ identifier: "Ana B", password: "x" });
  });

  it("gives nothing without both, or on another machine", () => {
    expect(at("http://localhost/console/login#as=Ana")).toBeUndefined();
    expect(at("http://localhost/console/login")).toBeUndefined();
    expect(
      at("https://atom.example.com/console/login#as=Ana&password=x"),
    ).toBeUndefined();
  });
});

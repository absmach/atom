import { afterEach, describe, expect, it, vi } from "vitest";

import { getDevLogin } from "./dev-login";

describe("getDevLogin", () => {
  afterEach(() => vi.unstubAllEnvs());

  it("fills in the person asked for on a development server", () => {
    vi.stubEnv("NODE_ENV", "development");
    vi.stubEnv("ATOM_UI_DEV_PASSWORD", "secret");
    expect(getDevLogin("Ana")).toEqual({
      identifier: "Ana",
      password: "secret",
    });
  });

  it("gives nothing without a password set or a person asked for", () => {
    vi.stubEnv("NODE_ENV", "development");
    expect(getDevLogin("Ana")).toBeUndefined();
    vi.stubEnv("ATOM_UI_DEV_PASSWORD", "secret");
    expect(getDevLogin(undefined)).toBeUndefined();
    expect(getDevLogin("")).toBeUndefined();
    expect(getDevLogin(["Ana", "Bo"])).toBeUndefined();
  });

  it("never gives the password away in production", () => {
    vi.stubEnv("NODE_ENV", "production");
    vi.stubEnv("ATOM_UI_DEV_PASSWORD", "secret");
    expect(getDevLogin("Ana")).toBeUndefined();
  });
});

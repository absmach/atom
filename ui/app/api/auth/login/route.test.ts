import { afterEach, expect, test, vi } from "vitest";
import { ATOM_UI_FORBIDDEN } from "@/lib/auth/constants";
import { POST } from "./route";

const login = {
  token: "fixture-session-token",
  entityId: "fixture-entity",
  sessionId: "fixture-session",
  expiresAt: "2099-01-01T00:00:00Z",
};

function signIn() {
  return POST(
    new Request("http://localhost/api/auth/login", {
      method: "POST",
      body: JSON.stringify({ identifier: "fixture", secret: "fixture" }),
    }),
  );
}

afterEach(() => vi.unstubAllGlobals());

test.each([true, false])(
  "Atom login issues UI cookies only when the session has admin access (%s)",
  async (atomUiAccess) => {
    const fetch = vi
      .fn()
      .mockResolvedValueOnce(Response.json({ data: { login } }))
      .mockResolvedValueOnce(Response.json({ data: { atomUiAccess } }));
    vi.stubGlobal("fetch", fetch);

    const response = await signIn();
    expect(fetch.mock.calls[1]?.[1].headers.authorization).toBe(
      `Bearer ${login.token}`,
    );
    if (atomUiAccess) {
      expect(response.status).toBe(200);
      expect(response.cookies.has("atom_token")).toBe(true);
      expect(response.cookies.has("atom_session")).toBe(true);
      expect(await response.json()).not.toHaveProperty("token");
    } else {
      expect(response.status).toBe(403);
      expect(response.headers.has("set-cookie")).toBe(false);
      expect(await response.json()).toMatchObject({
        message: ATOM_UI_FORBIDDEN,
      });
    }
  },
);

test("Atom login returns no UI cookies if the role check is unavailable", async () => {
  vi.stubGlobal(
    "fetch",
    vi
      .fn()
      .mockResolvedValueOnce(Response.json({ data: { login } }))
      .mockRejectedValueOnce(new Error("upstream unavailable")),
  );
  const response = await signIn();
  expect(response.status).toBe(503);
  expect(response.headers.has("set-cookie")).toBe(false);
});

test("Invalid credentials keep the authentication error", async () => {
  const fetch = vi
    .fn()
    .mockResolvedValueOnce(
      Response.json({ errors: [{ message: "invalid credentials" }] }),
    );
  vi.stubGlobal("fetch", fetch);
  const response = await signIn();
  expect(response.status).toBe(401);
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(await response.json()).toEqual({ message: "invalid credentials" });
});

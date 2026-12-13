// @vitest-environment node
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { GET, POST } from "./route";

vi.mock("@/lib/auth/session", () => ({
  getServerToken: async () => "owner-session",
}));
const tenant = crypto.randomUUID();
const url = `https://console.example.test/api/agents/definitions?tenant_id=${tenant}`;
const route = (path: string[]) => ({ params: Promise.resolve({ path }) });
beforeEach(() => {
  vi.stubEnv("ATOM_AGENTS_ENABLED", "true");
});
afterEach(() => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});
it("blocks the runner and unsafe requests without the UI header", async () => {
  const fetcher = vi.fn();
  vi.stubGlobal("fetch", fetcher);
  const req = new Request(url, { method: "POST" });
  expect((await POST(req, route(["runner", "claim"]))).status).toBe(404);
  expect((await POST(req, route(["definitions"]))).status).toBe(403);
  expect(
    (
      await POST(
        new Request(url, {
          method: "POST",
          headers: { "x-atom-digest": "1", "sec-fetch-site": "cross-site" },
        }),
        route(["definitions"]),
      )
    ).status,
  ).toBe(403);
  expect(fetcher).not.toHaveBeenCalled();
});
it("uses server session only, pins workspace and disables browser caching", async () => {
  const fetcher = vi.fn(async (_url: URL, _init: RequestInit) =>
    Response.json([]),
  );
  vi.stubGlobal("fetch", fetcher);
  const res = await GET(
    new Request(`${url}&owner_id=somebody`, {
      headers: { Authorization: "Bearer untrusted" },
    }),
    route(["definitions"]),
  );
  const [upstream, init] = fetcher.mock.calls[0];
  expect(upstream.pathname).toBe("/v1/agents/definitions");
  expect([...upstream.searchParams]).toEqual([["tenant_id", tenant]]);
  expect(new Headers(init.headers).get("authorization")).toBe(
    "Bearer owner-session",
  );
  expect(res.headers.get("cache-control")).toContain("no-store");
  expect(init.redirect).toBe("error");
});

it("hides the opt-in proxy by default and never replaces source files", async () => {
  const fetcher = vi.fn();
  vi.stubGlobal("fetch", fetcher);
  const file = route(["files", crypto.randomUUID()]);
  expect((await POST(new Request(url, { method: "POST" }), file)).status).toBe(
    405,
  );
  vi.stubEnv("ATOM_AGENTS_ENABLED", undefined);
  expect((await GET(new Request(url), file)).status).toBe(404);
  expect((await GET(new Request(url), route(["definitions"]))).status).toBe(
    404,
  );
  expect(fetcher).not.toHaveBeenCalled();
});

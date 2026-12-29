import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { afterSignIn, signInPath } from "./after-sign-in";
import {
  atomFetch,
  onSessionEnd,
  openSession,
  signOut,
  viewingEnded,
} from "./session";

describe("a session that ran out", () => {
  let signedIn: boolean;
  let refreshes: boolean;
  let asked: string[];

  beforeEach(() => {
    signedIn = false;
    refreshes = true;
    asked = [];
    vi.stubGlobal("fetch", async (path: string) => {
      asked.push(path);
      if (path === "/auth/refresh") signedIn = refreshes;
      return signedIn
        ? Response.json({ session: { entityId: "e1" } })
        : Response.json({ error: "missing authentication" }, { status: 401 });
    });
  });
  afterEach(() => vi.unstubAllGlobals());

  it("is renewed once for all the requests it stopped", async () => {
    const answers = await Promise.all([
      atomFetch("/app/models"),
      atomFetch("/database"),
    ]);
    expect(answers.map((a) => a.status)).toEqual([200, 200]);
    expect(asked.filter((path) => path === "/auth/refresh")).toHaveLength(1);
  });

  it("ends when it cannot be renewed, and says so", async () => {
    refreshes = false;
    const ended = vi.fn();
    const stop = onSessionEnd(ended);
    expect((await atomFetch("/app/models")).status).toBe(401);
    expect(ended).toHaveBeenCalledTimes(1);
    expect(await openSession()).toBeNull();
    stop();
  });

  it("is not mistaken for an Atom out of reach", async () => {
    vi.stubGlobal("fetch", async () =>
      Response.json({ error: "database unavailable" }, { status: 503 }),
    );
    await expect(openSession()).rejects.toThrow("database unavailable");
  });
});

describe("a page opened for one person", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("is opened anew once the browser is somebody else's", async () => {
    const reload = vi.fn();
    vi.stubGlobal("window", { location: { reload } });
    let who = "ana";
    const sent: (string | null)[] = [];
    vi.stubGlobal("fetch", async (_: string, init: RequestInit) => {
      const page = new Headers(init.headers).get("atom-caller");
      sent.push(page);
      return Response.json(
        {},
        {
          status: page && page !== who ? 409 : 200,
          headers: { "atom-caller": who },
        },
      );
    });
    await signOut();
    await atomFetch("/app/list");
    await atomFetch("/app/list");
    expect(reload).not.toHaveBeenCalled();
    who = "ada";
    for (let i = 0; i < 2; i++)
      expect((await atomFetch("/app/create")).status).toBe(409);
    expect(reload).toHaveBeenCalled();
    // Signing in on the page is no surprise to it.
    await signOut();
    expect((await atomFetch("/app/list")).status).toBe(200);
    expect(sent).toEqual([null, null, "ana", "ana", "ana", null, null]);
    await signOut();
  });

  it("is nobody's after a viewing, and does not renew a session", async () => {
    const asked: string[] = [];
    vi.stubGlobal("fetch", async (path: string) => {
      asked.push(path);
      return path === "/auth/session"
        ? Response.json({ authenticated: false, viewingEnded: true })
        : Response.json({ error: "the viewing has ended" }, { status: 401 });
    });
    expect((await atomFetch("/app/list")).status).toBe(401);
    expect(viewingEnded()).toBe(true);
    expect(await openSession()).toBeNull();
    expect(asked).toEqual(["/app/list", "/auth/session", "/auth/session"]);
  });
});

describe("where signing in leads", () => {
  it("is back to the page asked for, and only to the console's", () => {
    expect(signInPath("/tenants?tenants.page=2")).toBe(
      "/login?next=%2Ftenants%3Ftenants.page%3D2",
    );
    expect(afterSignIn("/tenants?tenants.page=2")).toBe(
      "/tenants?tenants.page=2",
    );
    for (const away of [
      null,
      "https://evil.test",
      "//evil.test",
      "/\\evil.test",
    ])
      expect(afterSignIn(away)).toBe("/home");
  });
});

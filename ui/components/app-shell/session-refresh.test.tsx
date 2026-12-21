import { TestNavigation } from "@atom/ui/testing";
import { cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SessionRefresh } from "@/components/app-shell/session-refresh";

const navigate = vi.fn();

function show(expiresAt: string) {
  render(
    <TestNavigation navigate={navigate}>
      <SessionRefresh expiresAt={expiresAt} />
    </TestNavigation>,
  );
}

describe("SessionRefresh", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-06-29T00:00:00Z"));
    navigate.mockReset();
  });

  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  /** Atom, which knows a session until `ends` and answers `renewal` to more. */
  function stubAtom(ends: string, renewal: () => Response) {
    const asked: string[] = [];
    let expiresAt = ends;
    vi.stubGlobal("fetch", async (path: string) => {
      asked.push(path);
      if (path === "/auth/session")
        return Response.json({ session: { expiresAt } });
      const answer = renewal();
      if (answer.ok) expiresAt = "2026-06-29T01:00:00Z";
      return answer;
    });
    return asked;
  }

  it("renews the session before it ends", async () => {
    const asked = stubAtom("2026-06-29T00:10:00Z", () => Response.json({}));
    show("2026-06-29T00:10:00Z");

    await vi.advanceTimersByTimeAsync(5 * 60 * 1000 - 1);
    expect(asked).toEqual([]);

    await vi.advanceTimersByTimeAsync(1);
    expect(asked).toEqual(["/auth/session", "/auth/refresh", "/auth/session"]);
    expect(navigate).not.toHaveBeenCalled();
  });

  it("leaves a session alone that another tab renewed", async () => {
    const asked = stubAtom("2026-06-29T02:00:00Z", () => Response.json({}));
    show("2026-06-29T00:10:00Z");
    await vi.advanceTimersByTimeAsync(5 * 60 * 1000);
    expect(asked).toEqual(["/auth/session"]);
  });

  it("asks to sign in again when the session cannot go on", async () => {
    const asked = stubAtom("2026-06-29T00:10:00Z", () =>
      Response.json({ error: "session revoked" }, { status: 401 }),
    );
    show("2026-06-29T00:10:00Z");
    await vi.advanceTimersByTimeAsync(5 * 60 * 1000);
    expect(asked).toContain("/auth/session/refresh");
    expect(navigate).toHaveBeenCalledWith("/login?reauth=1", { replace: true });
  });
});

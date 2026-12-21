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

  it("refreshes the session before it expires", async () => {
    const fetch = vi.fn(async () =>
      Response.json({ expiresAt: "2026-06-29T01:00:00Z" }),
    );
    vi.stubGlobal("fetch", fetch);

    show("2026-06-29T00:10:00Z");

    await vi.advanceTimersByTimeAsync(5 * 60 * 1000 - 1);
    expect(fetch).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(1);
    expect(fetch).toHaveBeenCalledWith("/api/auth/refresh", {
      credentials: "same-origin",
      method: "POST",
    });
    expect(navigate).not.toHaveBeenCalled();
  });

  it("redirects to reauth when refresh reports an auth failure", async () => {
    const fetch = vi.fn(async () =>
      Response.json({ message: "session expired" }, { status: 401 }),
    );
    vi.stubGlobal("fetch", fetch);

    show("2026-06-29T00:10:00Z");

    await vi.advanceTimersByTimeAsync(5 * 60 * 1000);

    expect(navigate).toHaveBeenCalledWith("/login?reauth=1", {
      replace: true,
    });
  });
});

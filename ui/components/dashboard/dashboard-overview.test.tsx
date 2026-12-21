import { TestNavigation } from "@atom/ui/testing";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DashboardOverview } from "@/components/dashboard/dashboard-overview";

/** Answers every query with zeros, but those on the platform with `refusal`. */
function stubAtom(refusal: { message: string; extensions?: object }) {
  vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
    const { query } = JSON.parse(String(init.body)) as { query: string };
    if (/systemStatus|expiringCredentials/.test(query))
      return Response.json({ data: null, errors: [refusal] });
    const names = [...query.matchAll(/^\s{4}(\w+)[:(]/gm)].map((m) => m[1]);
    return Response.json({
      data: Object.fromEntries(names.map((name) => [name, { total: 0 }])),
    });
  });
}

function show() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  render(
    <QueryClientProvider client={client}>
      <TestNavigation>
        <DashboardOverview />
      </TestNavigation>
    </QueryClientProvider>,
  );
}

describe("DashboardOverview", () => {
  beforeEach(() => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("leaves out what only the platform's admins may read", async () => {
    stubAtom({ message: "forbidden", extensions: { code: "FORBIDDEN" } });
    show();
    expect(await screen.findByText("Authorization allowed")).toBeTruthy();
    await waitFor(() =>
      expect(screen.queryByText("Attention Needed")).toBeNull(),
    );
    expect(screen.queryByText("Access denied")).toBeNull();
  });

  it("still says when those widgets fail for another reason", async () => {
    stubAtom({ message: "database error" });
    show();
    expect(
      await screen.findByText("Production posture is unavailable"),
    ).toBeTruthy();
    expect(await screen.findByText("Widget failed to load")).toBeTruthy();
  });
});

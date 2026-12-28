import { TestNavigation } from "@atom/ui/testing";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Home } from "@/components/home/home";

const NOTE = {
  name: "Note",
  built_in: false,
  in_tenant: true,
  atoms_own: false,
  fields: [],
};

/** Atom with an app of one model, these tenants, and so many keys that expire. */
function atom({ tenants, expiring }: { tenants: string[]; expiring?: number }) {
  const asked: string[] = [];
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body ?? "{}"));
    if (url.endsWith("/app/models")) return Response.json({ items: [NOTE] });
    if (url.endsWith("/app/list")) {
      asked.push(body.tenant_id);
      return Response.json({ items: [], next: null, total: 41 });
    }
    const { query } = body as { query: string };
    if (query.includes("HomeAttention"))
      return Response.json(
        expiring === undefined
          ? {
              data: null,
              errors: [
                { message: "forbidden", extensions: { code: "FORBIDDEN" } },
              ],
            }
          : {
              data: {
                systemStatus: { signingKeyState: null },
                expiringCredentials: Array(expiring).fill({ id: "1" }),
              },
            },
      );
    if (query.includes("TenantPicker"))
      return Response.json({
        data: {
          tenants: {
            items: tenants.map((id) => ({ id, name: id, alias: null })),
          },
        },
      });
    if (query.includes("HomeCounts"))
      return Response.json({
        data: Object.fromEntries(
          ["human", "device", "service", "workload", "application"].map((k) => [
            k,
            { total: k === "human" ? 3 : 0 },
          ]),
        ),
      });
    return Response.json({ data: { auditLogs: { total: 0, items: [] } } });
  });
  render(
    <QueryClientProvider
      client={
        new QueryClient({ defaultOptions: { queries: { retry: false } } })
      }
    >
      <TestNavigation>
        <Home />
      </TestNavigation>
    </QueryClientProvider>,
  );
  return asked;
}

describe("Home", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("opens the only tenant's records, and says no more than there is", async () => {
    const asked = atom({ tenants: ["acme"] });
    expect(await screen.findByText("41")).toBeTruthy();
    expect(asked).toEqual(["acme"]);
    expect(await screen.findByText("3")).toBeTruthy();
    expect(screen.queryByText("Devices")).toBeNull();
    expect(screen.queryByText("Needs attention")).toBeNull();
    expect(screen.queryByText("Access denied")).toBeNull();
  });

  it("asks whose records to show where there are several tenants", async () => {
    const asked = atom({ tenants: ["acme", "globex"], expiring: 2 });
    expect(await screen.findByText(/Choose a tenant/)).toBeTruthy();
    expect(
      await screen.findByText("2 credentials expire within 30 days"),
    ).toBeTruthy();
    await waitFor(() => expect(asked).toEqual([]));
  });
});

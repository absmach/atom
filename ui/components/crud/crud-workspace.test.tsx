import { TestNavigation } from "@atom/ui/testing";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TenantContext } from "@/components/app-shell/tenant-provider";
import { CrudWorkspace } from "@/components/crud/crud-workspace";

type Asked = { query: string; variables: Record<string, unknown> };

describe("CrudWorkspace", () => {
  let asked: Asked[];
  let answer: (request: Asked) => unknown;

  beforeEach(() => {
    asked = [];
    vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
      const request = JSON.parse(String(init.body)) as Asked;
      asked.push(request);
      return Response.json(answer(request));
    });
  });
  afterEach(() => {
    cleanup();
    client.clear();
    vi.unstubAllGlobals();
  });

  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });

  function show(
    resourceKey: string,
    {
      search = "",
      selected = "global",
      tenantId = undefined as string | undefined,
    } = {},
  ) {
    render(
      <QueryClientProvider client={client}>
        <TestNavigation search={search}>
          <TenantContext.Provider
            value={{
              selection: { id: selected, name: selected },
              setTenant: () => {},
            }}
          >
            <CrudWorkspace resourceKey={resourceKey} tenantId={tenantId} />
          </TenantContext.Provider>
        </TestNavigation>
      </QueryClientProvider>,
    );
  }

  const refusal = (code: string, message: string) => ({
    data: null,
    errors: [{ message, extensions: { code } }],
  });

  it("asks for what the address says, within the tenant selected", async () => {
    answer = () => ({
      data: { entities: { total: 30, items: [{ id: "e1", name: "Ada" }] } },
    });
    show("entities", {
      search:
        "entities.page=2&entities.limit=10&entities.q=ad&entities.order=name",
      selected: "t1",
    });
    expect(await screen.findByText("Ada")).toBeTruthy();
    expect(asked.find((r) => r.query.includes("Entities("))?.variables).toEqual(
      {
        limit: 10,
        offset: 10,
        q: "ad",
        order: "name",
        dir: "asc",
        tenantId: "t1",
      },
    );
  });

  it("shows a tenant's certificates on its page, whichever is selected", async () => {
    answer = () => ({ data: { certificates: { total: 0, items: [] } } });
    show("pki-certificates", { selected: "t1", tenantId: "t2" });
    expect(await screen.findByText(/No pki certificates found/)).toBeTruthy();
    expect(asked[0].variables.tenantId).toBe("t2");
  });

  it("lists what comes whole a page at a time", async () => {
    const items = Array.from({ length: 21 }, (_, i) => ({
      id: `a${i}`,
      subject: `CN=${i}`,
    }));
    answer = () => ({ data: { pkiAuthorities: items } });
    show("pki-authorities", { search: "pki-authorities.page=2" });
    expect(await screen.findByText("CN=20")).toBeTruthy();
    expect(screen.queryByText("CN=19")).toBeNull();
  });

  it("tells a refusal from a failure, and shows no rows for either", async () => {
    answer = () => refusal("FORBIDDEN", "forbidden");
    show("tenants");
    expect(await screen.findByText("Access denied")).toBeTruthy();
    expect(asked).toHaveLength(1);
    expect(screen.queryByRole("table")).toBeNull();
    cleanup();
    client.clear();

    answer = () => refusal("BAD_REQUEST", "no such field");
    show("tenants");
    expect(await screen.findByText("Tenants could not be loaded")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
    expect(screen.queryByRole("table")).toBeNull();
  });
});

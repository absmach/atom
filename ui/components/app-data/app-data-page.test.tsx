import type { AppField, AppModel } from "@atom/records/model";
import { TestNavigation } from "@atom/ui/testing";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppDataPage } from "@/components/app-data/app-data-page";
import { TenantContext } from "@/components/app-shell/tenant-provider";

const mocks = vi.hoisted(() => ({
  push: vi.fn(),
  search: "",
}));

function field(name: string, type = "text", more: Partial<AppField> = {}) {
  return {
    name,
    type,
    optional: false,
    tenant: false,
    required: true,
    kept: false,
    ...more,
  };
}

function model(name: string, fields: AppField[], built_in = false): AppModel {
  return {
    name,
    built_in,
    principal: false,
    atoms_own: false,
    in_tenant: true,
    fields,
  };
}

const tenant = field("workspace", "ref", { target: "Workspace", tenant: true });
const models = [
  model("Channel", [tenant, field("name")]),
  model("Alarm", [
    tenant,
    field("channel", "ref", { target: "Channel" }),
    field("cause"),
    field("createdAt", "timestamp"),
    field("metadata", "json"),
  ]),
  model("Agent", [field("name")], true),
];

describe("AppDataPage", () => {
  const queries: Record<string, unknown>[] = [];
  let records: Record<string, unknown>[];
  let total: number;
  let tenants: string[];

  beforeEach(() => {
    queries.length = 0;
    records = [];
    total = 0;
    tenants = [];
    mocks.push.mockReset();
    mocks.search = "";
    vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
      if (url === "/app/models")
        return Response.json({ tenant_model: "Workspace", items: models });
      const asked = JSON.parse(String(init.body));
      if (url === "/graphql") {
        const items = tenants.map((id) => ({ id, name: id, alias: null }));
        return Response.json({
          data: { tenants: { items, total: items.length } },
        });
      }
      queries.push(asked);
      // As Atom answers: as many as asked for, and a count only if asked.
      const items = records.slice(0, asked.limit ?? records.length);
      return Response.json(asked.total ? { items, total } : { items });
    });
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  function show(tenantId = "t1") {
    render(
      <QueryClientProvider client={new QueryClient()}>
        <TenantContext.Provider
          value={{
            selection: { id: tenantId, name: "Acme" },
            setTenant: () => {},
          }}
        >
          <TestNavigation
            pathname="/data"
            search={mocks.search}
            navigate={mocks.push}
          >
            <AppDataPage />
          </TestNavigation>
        </TenantContext.Provider>
      </QueryClientProvider>,
    );
  }

  it("offers the app's models, and not Atom's own", async () => {
    show();
    await userEvent.click(await screen.findByRole("button", { name: "Alarm" }));
    expect(mocks.push).toHaveBeenCalledWith("/data?model=Alarm");
    expect(screen.queryByRole("button", { name: "Agent" })).toBeNull();
  });

  it("asks which of several tenants before it lists records inside one", async () => {
    tenants = ["acme", "globex"];
    show("global");
    expect(await screen.findByText(/Whose do you want to see/)).toBeTruthy();
    expect(queries).toEqual([]);
  });

  it("opens the only tenant by itself", async () => {
    tenants = ["acme"];
    show("global");
    await waitFor(() => expect(queries[0]?.tenant_id).toBe("acme"));
  });

  it("shows the name of a reference, or its id when the name is hidden", async () => {
    mocks.search = "model=Alarm";
    records = [
      { id: "a1", channel: "11111111-aaaa", "channel.name": "telemetry" },
      { id: "a2", channel: "22222222-bbbb", "channel.name": null },
    ];
    total = 2;
    show();
    expect(await screen.findByText("telemetry")).toBeTruthy();
    expect(screen.getByText("22222222…")).toBeTruthy();
    expect(queries[0]).toMatchObject({
      model: "Alarm",
      tenant_id: "t1",
      joins: ["channel"],
      sort: { field: "createdAt", desc: true },
    });
  });

  it("starts the next page after the last record shown", async () => {
    records = Array.from({ length: 21 }, (_, i) => ({
      id: `c${i + 1}`,
      name: `telemetry ${String(i + 1).padStart(2, "0")}`,
    }));
    total = 21;
    show();
    await screen.findByText("telemetry 20");
    expect(screen.queryByText("telemetry 21")).toBeNull();
    expect(await screen.findByText("1–20 of 21")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Next page" }));
    const pages = () => queries.filter((q) => q.total === false);
    await waitFor(() =>
      expect(pages().at(-1)?.after).toEqual({
        sort: "telemetry 20",
        id: "c20",
      }),
    );
  });

  it("has no next page when no record comes after the page, whatever the count", async () => {
    records = Array.from({ length: 20 }, (_, i) => ({
      id: `c${i + 1}`,
      name: `telemetry ${String(i + 1).padStart(2, "0")}`,
    }));
    // A count from before others removed records.
    total = 25;
    show();
    await screen.findByText("telemetry 20");
    expect(
      screen
        .getByRole("button", { name: "Next page" })
        .hasAttribute("disabled"),
    ).toBe(true);
    // The page is asked without a count; the count once, apart.
    expect(queries.filter((q) => q.total === true)).toHaveLength(1);
    expect(queries.find((q) => q.total === false)?.limit).toBe(21);
  });
});

import { SidebarProvider } from "@atom/ui/sidebar";
import { TestNavigation } from "@atom/ui/testing";
import { TooltipProvider } from "@atom/ui/tooltip";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TenantProvider, useTenant } from "./tenant-provider";
import { TenantSwitcher } from "./tenant-switcher";

const TEAMS = Array.from({ length: 120 }, (_, i) => ({
  id: `t${i}`,
  name: `Team ${String(i).padStart(3, "0")}`,
  alias: null,
}));

function Selected() {
  const { selection } = useTenant();
  return <output>{`${selection.id} ${selection.name}`}</output>;
}

describe("TenantSwitcher", () => {
  beforeEach(() => {
    vi.stubGlobal("matchMedia", () => ({
      matches: false,
      addEventListener() {},
      removeEventListener() {},
    }));
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    Element.prototype.scrollIntoView = () => {};
    vi.stubGlobal("fetch", async (_: string, init: RequestInit) => {
      const { id, q, limit, offset } = JSON.parse(String(init.body)).variables;
      const found = TEAMS.filter(
        (t) => (!id || t.id === id) && (!q || t.name.includes(q)),
      );
      const items = found.slice(offset, offset + limit);
      return Response.json({ data: { tenants: { items } } });
    });
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    // biome-ignore lint/suspicious/noDocumentCookie: what the provider keeps.
    document.cookie = "atom_tenant=; max-age=0; path=/";
  });

  const show = (own: string | null) =>
    render(
      <QueryClientProvider client={new QueryClient()}>
        <TestNavigation>
          <TenantProvider>
            <TooltipProvider>
              <SidebarProvider>
                <TenantSwitcher own={own} />
                <Selected />
              </SidebarProvider>
            </TooltipProvider>
          </TenantProvider>
        </TestNavigation>
      </QueryClientProvider>,
    );

  it("finds one past the first page, and goes back to every tenant", async () => {
    show(null);
    fireEvent.click(screen.getByText("Every tenant"));
    await screen.findByText("Team 000");
    expect(screen.queryByText("Team 119")).toBeNull();
    fireEvent.change(screen.getByPlaceholderText("Find a tenant"), {
      target: { value: "119" },
    });
    await screen.findByText("Team 119");
    fireEvent.keyDown(screen.getByPlaceholderText("Find a tenant"), {
      key: "Enter",
    });
    expect(await screen.findByText("t119 Team 119")).toBeTruthy();
    fireEvent.click(screen.getByText("Tenant"));
    fireEvent.change(screen.getByPlaceholderText("Find a tenant"), {
      target: { value: "" },
    });
    fireEvent.click(await screen.findByText("Global"));
    expect(await screen.findByText("global Global")).toBeTruthy();
  });

  it("names the one picked last time", async () => {
    // biome-ignore lint/suspicious/noDocumentCookie: as the provider keeps it.
    document.cookie = "atom_tenant=t110; path=/";
    show(null);
    expect(await screen.findByText("t110 Team 110")).toBeTruthy();
  });

  it("offers a member's own tenant that the rules do not show", async () => {
    show("hidden");
    fireEvent.click(screen.getByText("Every tenant"));
    fireEvent.click(await screen.findByText("Your tenant"));
    expect(await screen.findByText("hidden Your tenant")).toBeTruthy();
  });
});

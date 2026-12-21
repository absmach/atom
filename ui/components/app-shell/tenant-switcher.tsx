"use client";

import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@atom/ui/dropdown-menu";
import { useNavigation } from "@atom/ui/navigation";
import {
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  useSidebar,
} from "@atom/ui/sidebar";
import { useQuery } from "@tanstack/react-query";
import { Building2, Check, ChevronsUpDown, Globe2 } from "lucide-react";
import * as React from "react";
import { useTenant } from "@/components/app-shell/tenant-provider";
import { graphqlClient } from "@/lib/graphql/client";
import {
  GLOBAL_TENANT,
  type TenantSelection,
  tenantLabel,
} from "@/lib/tenant/context";

const GLOBAL_OPTION: TenantSelection = { id: GLOBAL_TENANT, name: "Global" };

const TENANTS_QUERY = `
  query TenantSwitcher {
    tenants(limit: 100, offset: 0) {
      items { id name alias }
    }
  }
`;

type TenantsData = {
  tenants: { items: { id: string; name: string; alias: string | null }[] };
};

export function TenantSwitcher({
  own,
}: {
  /** The tenant the caller belongs to, if to one. */
  own: string | null;
}) {
  const { isMobile } = useSidebar();
  const { selection, setTenant } = useTenant();
  const { pathname, navigate } = useNavigation();

  const { data } = useQuery({
    queryKey: ["tenant-switcher"],
    queryFn: ({ signal }) =>
      graphqlClient<TenantsData>({ query: TENANTS_QUERY, signal }),
    staleTime: 60_000,
  });

  const tenantOptions = React.useMemo<TenantSelection[]>(() => {
    const all = data?.tenants.items ?? [];
    const listed = all.map((t) => ({ id: t.id, name: t.name }));
    // The app's rules may not let its members read the tenant itself.
    return data && own && !listed.some((t) => t.id === own)
      ? [...listed, { id: own, name: "Your tenant" }]
      : listed;
  }, [data, own]);
  const options = React.useMemo(
    () => [GLOBAL_OPTION, ...tenantOptions],
    [tenantOptions],
  );

  // Resolve the display name for the ID seeded from the cookie once tenants load.
  React.useEffect(() => {
    if (!data || selection.id === GLOBAL_TENANT) return;
    const match = options.find((o) => o.id === selection.id);
    if (match && match.name !== selection.name) setTenant(match);
  }, [data, selection.id, selection.name, options, setTenant]);

  const Icon = selection.id === GLOBAL_TENANT ? Globe2 : Building2;
  const label = tenantLabel(selection);
  const scope = selection.id === GLOBAL_TENANT ? "Every tenant" : "Tenant";

  return (
    <SidebarMenu>
      <SidebarMenuItem>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <SidebarMenuButton
              size="lg"
              tooltip={label}
              className="border bg-card group-data-[collapsible=icon]:border-transparent group-data-[collapsible=icon]:bg-transparent data-[state=open]:bg-sidebar-accent"
            >
              <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-tint text-link">
                <Icon />
              </span>
              <span className="grid flex-1 leading-tight">
                <span className="truncate font-semibold text-foreground">
                  {label}
                </span>
                <span className="text-xs text-muted-foreground">{scope}</span>
              </span>
              <ChevronsUpDown className="ml-auto shrink-0 text-muted-foreground group-data-[collapsible=icon]:hidden" />
            </SidebarMenuButton>
          </DropdownMenuTrigger>
          <DropdownMenuContent
            className="w-56"
            side={isMobile ? "bottom" : "right"}
            align="start"
            sideOffset={4}
          >
            <DropdownMenuLabel>Tenant context</DropdownMenuLabel>
            <DropdownMenuSeparator />
            {options.map((option) => (
              <DropdownMenuItem
                key={option.id}
                onClick={() => {
                  setTenant(option);
                  // App data asks for a tenant: stay there once it has one.
                  if (pathname !== "/data") navigate("/dashboard");
                }}
              >
                <span className="flex-1">{option.name}</span>
                {selection.id === option.id ? (
                  <Check className="size-4" />
                ) : null}
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      </SidebarMenuItem>
    </SidebarMenu>
  );
}

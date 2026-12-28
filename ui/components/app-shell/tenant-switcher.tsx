"use client";

import { useNavigation } from "@atom/ui/navigation";
import {
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  useSidebar,
} from "@atom/ui/sidebar";
import { useQuery } from "@tanstack/react-query";
import { Building2, ChevronsUpDown, Globe2 } from "lucide-react";
import * as React from "react";
import { useTenant } from "@/components/app-shell/tenant-provider";
import { TenantPicker, tenantOption } from "@/components/tenants/tenant-picker";
import { GLOBAL_TENANT, tenantLabel } from "@/lib/tenant/context";

const GLOBAL = { value: GLOBAL_TENANT, label: "Global" };
const YOURS = "Your tenant";

/** Undefined until Atom has said, and null for one it does not show. */
function useTenantOption(id: string | null) {
  return useQuery({
    queryKey: ["tenant-picker", "selected", id],
    queryFn: ({ signal }) => (id ? tenantOption(id, signal) : null),
    enabled: id !== null,
    staleTime: 60_000,
  }).data;
}

export function TenantSwitcher({
  own,
}: {
  /** The tenant the caller belongs to, if to one. */
  own: string | null;
}) {
  const { isMobile } = useSidebar();
  const { selection, setTenant } = useTenant();
  const { pathname, navigate } = useNavigation();
  const picked = selection.id === GLOBAL_TENANT ? null : selection.id;

  // The one picked last time is known by its id until this gives its name.
  const named = useTenantOption(picked);
  // The app's rules may not let its members read the tenant itself.
  const hidden = useTenantOption(own) === null ? own : null;
  const first = React.useMemo(
    () => [GLOBAL, ...(hidden ? [{ value: hidden, label: YOURS }] : [])],
    [hidden],
  );
  const name = named?.label ?? (picked && picked === hidden ? YOURS : null);
  React.useEffect(() => {
    if (picked && name && name !== selection.name)
      setTenant({ id: picked, name });
  }, [picked, name, selection.name, setTenant]);

  const Icon = picked ? Building2 : Globe2;
  const label = tenantLabel(selection);

  return (
    <SidebarMenu>
      <SidebarMenuItem>
        <TenantPicker
          value={selection.id}
          first={first}
          content={{ side: isMobile ? "bottom" : "right", className: "w-64" }}
          onChange={(id, { label }) => {
            setTenant({ id, name: label });
            // App data asks for a tenant: stay there once it has one.
            if (pathname !== "/data") navigate("/dashboard");
          }}
          trigger={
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
                <span className="text-xs text-muted-foreground">
                  {picked ? "Tenant" : "Every tenant"}
                </span>
              </span>
              <ChevronsUpDown className="ml-auto shrink-0 text-muted-foreground group-data-[collapsible=icon]:hidden" />
            </SidebarMenuButton>
          }
        />
      </SidebarMenuItem>
    </SidebarMenu>
  );
}

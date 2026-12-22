"use client";

import { BrandMark } from "@atom/ui/brand";
import { Link, useNavigation } from "@atom/ui/navigation";
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarInset,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarProvider,
  SidebarRail,
  SidebarTrigger,
} from "@atom/ui/sidebar";
import { ChevronRight } from "lucide-react";
import * as React from "react";
import { isAt, navSections, placeOf } from "@/components/app-shell/navigation";
import { SessionRefresh } from "@/components/app-shell/session-refresh";
import {
  TenantProvider,
  useTenant,
} from "@/components/app-shell/tenant-provider";
import { TenantSwitcher } from "@/components/app-shell/tenant-switcher";
import { ThemeToggle } from "@/components/app-shell/theme-toggle";
import { UserNav } from "@/components/app-shell/user-nav";
import type { Session } from "@/lib/auth/session";
import { GLOBAL_TENANT, tenantLabel } from "@/lib/tenant/context";

/** Where the console keeps whether its sidebar is open. */
const SIDEBAR = "atom-sidebar";

export function AppShell({
  children,
  caller,
}: {
  children: React.ReactNode;
  caller: { session: Session; name: string; kind?: string };
}) {
  const [open, setOpen] = React.useState(
    () => localStorage.getItem(SIDEBAR) !== "closed",
  );
  const keep = React.useCallback((open: boolean) => {
    setOpen(open);
    localStorage.setItem(SIDEBAR, open ? "open" : "closed");
  }, []);
  return (
    <TenantProvider>
      {caller.session.expiresAt ? (
        <SessionRefresh expiresAt={caller.session.expiresAt} />
      ) : null}
      <SidebarProvider open={open} onOpenChange={keep}>
        <AppSidebar
          entityName={caller.name}
          entityKind={caller.kind}
          tenantId={caller.session.tenantId}
        />
        <SidebarInset className="wash min-w-0">
          <header className="flex h-12 shrink-0 items-center gap-2 px-3 lg:px-5">
            <SidebarTrigger />
            <Breadcrumb />
            <ThemeToggle />
          </header>
          <main>
            <div className="mx-auto flex w-full flex-col gap-6 px-4 pt-2 pb-8 sm:px-6 lg:px-8">
              {children}
            </div>
          </main>
        </SidebarInset>
      </SidebarProvider>
    </TenantProvider>
  );
}

function Breadcrumb() {
  const { selection } = useTenant();
  const { item, title, below } = placeOf(useNavigation().pathname);
  return (
    <nav
      aria-label="Breadcrumb"
      className="flex min-w-0 grow items-center gap-1.5 text-xs text-muted-foreground"
    >
      <Link href="/dashboard" className="truncate hover:text-foreground">
        {tenantLabel(selection)}
      </Link>
      <ChevronRight aria-hidden="true" className="size-3.5 shrink-0" />
      {item && below ? (
        <Link href={item.href} className="truncate hover:text-foreground">
          {item.title}
        </Link>
      ) : (
        <span
          aria-current="page"
          className="truncate font-medium text-foreground"
        >
          {item?.title ?? title}
        </span>
      )}
    </nav>
  );
}

function AppSidebar({
  entityName,
  entityKind,
  tenantId,
}: {
  entityName: string;
  entityKind?: string;
  tenantId: string | null;
}) {
  const { pathname } = useNavigation();
  const { selection } = useTenant();
  const isTenantScoped = selection.id !== GLOBAL_TENANT;
  const visibleSections = navSections
    .map((section) => ({
      ...section,
      items: isTenantScoped
        ? section.items.filter((item) => item.href !== "/tenants")
        : section.items,
    }))
    .filter((section) => section.items.length > 0);

  return (
    <Sidebar collapsible="icon">
      <SidebarHeader>
        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton
              size="lg"
              asChild
              tooltip="Atom"
              className="hover:bg-transparent active:bg-transparent"
            >
              <Link href="/dashboard">
                <BrandMark />
                <span className="text-lg font-semibold tracking-tight text-foreground">
                  Atom
                </span>
              </Link>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
        <TenantSwitcher own={tenantId} />
      </SidebarHeader>

      <SidebarContent>
        {visibleSections.map((section) => (
          <SidebarGroup key={section.items[0].href} className="py-1">
            {section.title ? (
              <SidebarGroupLabel className="h-7 text-[0.68rem] font-semibold tracking-wider uppercase">
                {section.title}
              </SidebarGroupLabel>
            ) : null}
            <SidebarGroupContent>
              <SidebarMenu className="gap-0.5">
                {section.items.map((item) => (
                  <SidebarMenuItem key={item.href}>
                    <SidebarMenuButton
                      asChild
                      isActive={isAt(pathname, item.href)}
                      tooltip={item.title}
                      className="font-medium data-active:bg-tint data-active:text-link"
                    >
                      <Link href={item.href}>
                        <item.icon />
                        <span>{item.title}</span>
                      </Link>
                    </SidebarMenuButton>
                  </SidebarMenuItem>
                ))}
              </SidebarMenu>
            </SidebarGroupContent>
          </SidebarGroup>
        ))}
      </SidebarContent>

      <SidebarFooter className="border-t">
        <UserNav entityName={entityName} entityKind={entityKind} />
      </SidebarFooter>

      <SidebarRail />
    </Sidebar>
  );
}

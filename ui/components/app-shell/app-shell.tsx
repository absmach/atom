"use client";

import { BrandMark } from "@atom/ui/brand";
import { cn } from "@atom/ui/cn";
import { Link, useNavigation } from "@atom/ui/navigation";
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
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
import {
  ADVANCED,
  isAt,
  NAV,
  type NavItem,
  placeOf,
} from "@/components/app-shell/navigation";
import { SessionRefresh } from "@/components/app-shell/session-refresh";
import {
  TenantProvider,
  useTenant,
} from "@/components/app-shell/tenant-provider";
import { TenantSwitcher } from "@/components/app-shell/tenant-switcher";
import { ThemeToggle } from "@/components/app-shell/theme-toggle";
import { UserNav } from "@/components/app-shell/user-nav";
import { ViewingBar } from "@/components/app-shell/viewing-bar";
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
  const { pathname } = useNavigation();
  return (
    <TenantProvider>
      {caller.session.expiresAt && !caller.session.viewer ? (
        <SessionRefresh expiresAt={caller.session.expiresAt} />
      ) : null}
      <SidebarProvider open={open} onOpenChange={keep}>
        <AppSidebar
          entityName={caller.name}
          entityKind={caller.kind}
          tenantId={caller.session.tenantId}
        />
        <SidebarInset className="wash min-w-0">
          {caller.session.viewer ? (
            <ViewingBar name={caller.name} until={caller.session.expiresAt} />
          ) : null}
          <header className="flex h-12 shrink-0 items-center gap-2 px-3 lg:px-5">
            <SidebarTrigger />
            <Breadcrumb />
            <ThemeToggle />
          </header>
          <div>
            <div
              key={pathname}
              className="mx-auto flex w-full animate-arrive flex-col gap-6 px-4 pt-4 pb-12 sm:px-6 lg:px-8"
            >
              {children}
            </div>
          </div>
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
      <Link href="/home" className="truncate hover:text-foreground">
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
  const advanced = ADVANCED.some((i) => isAt(pathname, i.href));
  const [more, setMore] = React.useState(advanced);
  // On one of its pages it is open, however one came there.
  React.useEffect(() => {
    if (advanced) setMore(true);
  }, [advanced]);
  const main = isTenantScoped ? NAV.filter((i) => i.href !== "/tenants") : NAV;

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
              <Link href="/home">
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
        <SidebarGroup>
          <Items items={main} at={pathname} />
        </SidebarGroup>
        <SidebarGroup className="pt-0">
          <SidebarMenu>
            <SidebarMenuItem>
              <SidebarMenuButton
                aria-expanded={more}
                tooltip="Advanced"
                className="text-muted-foreground"
                onClick={() => setMore(!more)}
              >
                <ChevronRight
                  className={cn("transition-transform", more && "rotate-90")}
                />
                <span>Advanced</span>
              </SidebarMenuButton>
            </SidebarMenuItem>
          </SidebarMenu>
          {more ? (
            <div className="animate-arrive">
              <Items items={ADVANCED} at={pathname} />
            </div>
          ) : null}
        </SidebarGroup>
      </SidebarContent>

      <SidebarFooter className="border-t">
        <UserNav entityName={entityName} entityKind={entityKind} />
      </SidebarFooter>

      <SidebarRail />
    </Sidebar>
  );
}

function Items({ items, at }: { items: NavItem[]; at: string }) {
  return (
    <SidebarMenu className="gap-0.5">
      {items.map((item) => (
        <SidebarMenuItem key={item.href}>
          <SidebarMenuButton
            asChild
            isActive={isAt(at, item.href)}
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
  );
}

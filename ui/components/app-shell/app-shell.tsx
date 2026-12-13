"use client";

import {
  Activity,
  Boxes,
  Braces,
  Building2,
  Code2,
  FileKey,
  FileText,
  Fingerprint,
  Home,
  KeyRound,
  Landmark,
  Link2,
  ScrollText,
  Server,
  ShieldCheck,
  Users,
  Wrench,
} from "lucide-react";
import Link from "next/link";
import { usePathname } from "next/navigation";
import type * as React from "react";
import { Fragment } from "react";
import { SessionRefresh } from "@/components/app-shell/session-refresh";
import {
  TenantProvider,
  useTenant,
} from "@/components/app-shell/tenant-provider";
import { TenantSwitcher } from "@/components/app-shell/tenant-switcher";
import { UserNav } from "@/components/app-shell/user-nav";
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
  SidebarSeparator,
  SidebarTrigger,
} from "@/components/ui/sidebar";
import { GLOBAL_TENANT } from "@/lib/tenant/context";

type NavItem = {
  title: string;
  href: string;
  icon: React.ElementType;
};
type NavSection = {
  title: string;
  items: NavItem[];
};

const navSections: NavSection[] = [
  {
    title: "Overview",
    items: [
      { title: "Dashboard", href: "/dashboard", icon: Home },
      { title: "Document digest", href: "/agents", icon: FileText },
      { title: "Tenants", href: "/tenants", icon: Building2 },
    ],
  },
  {
    title: "Identity & Access",
    items: [
      { title: "Entities", href: "/entities", icon: Fingerprint },
      { title: "Profiles", href: "/profiles", icon: Braces },
      { title: "Groups", href: "/groups", icon: Users },
      { title: "Resources", href: "/resources", icon: Server },
      { title: "Roles", href: "/roles", icon: ShieldCheck },
      { title: "Permission Blocks", href: "/permission-blocks", icon: Boxes },
      { title: "Actions", href: "/actions", icon: KeyRound },
      { title: "Direct Policies", href: "/policies", icon: ShieldCheck },
      { title: "Authorization", href: "/authz", icon: Activity },
      { title: "Audit", href: "/audit", icon: ScrollText },
    ],
  },
  {
    title: "Operations",
    items: [
      { title: "System Health", href: "/operations/health", icon: Activity },
      {
        title: "Signing Keys",
        href: "/operations/signing-keys",
        icon: KeyRound,
      },
    ],
  },
  {
    title: "PKI",
    items: [
      { title: "Authorities", href: "/pki/authorities", icon: Landmark },
      { title: "Certificates", href: "/pki/certificates", icon: FileKey },
      { title: "PKI Actions", href: "/pki/actions", icon: Wrench },
    ],
  },
  {
    title: "Developer",
    items: [
      { title: "Endpoints", href: "/endpoints", icon: Link2 },
      { title: "Playground", href: "/playground", icon: Code2 },
    ],
  },
];

export function AppShell({
  agentsEnabled = false,
  children,
  entityName,
  entityKind,
  sessionExpiresAt,
}: {
  children: React.ReactNode;
  entityName: string;
  agentsEnabled?: boolean;
  entityKind?: string;
  sessionExpiresAt: string;
}) {
  return (
    <TenantProvider>
      <SessionRefresh expiresAt={sessionExpiresAt} />
      <SidebarProvider>
        <AppSidebar
          agentsEnabled={agentsEnabled}
          entityName={entityName}
          entityKind={entityKind}
        />
        <SidebarInset>
          <header className="flex h-12 shrink-0 items-center gap-2 px-3">
            <SidebarTrigger />
          </header>
          <main>
            <div className="mx-auto flex w-full flex-col gap-6 p-4 sm:p-6 lg:p-8">
              {children}
            </div>
          </main>
        </SidebarInset>
      </SidebarProvider>
    </TenantProvider>
  );
}

function AppSidebar({
  agentsEnabled = false,
  entityName,
  entityKind,
}: {
  entityName: string;
  agentsEnabled?: boolean;
  entityKind?: string;
}) {
  const pathname = usePathname();
  const { selection } = useTenant();
  const isTenantScoped = selection.id !== GLOBAL_TENANT;
  const visibleSections = navSections
    .map((section) => ({
      ...section,
      items: (isTenantScoped
        ? section.items.filter((item) => item.href !== "/tenants")
        : section.items
      ).filter((item) => agentsEnabled || item.href !== "/agents"),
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
                <div className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-primary text-primary-foreground text-sm font-bold">
                  A
                </div>
                <span className="text-lg font-bold">Atom</span>
              </Link>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarHeader>

      <SidebarContent>
        <SidebarSeparator className="mb-2" />

        <SidebarGroup>
          <SidebarGroupContent>
            <TenantSwitcher />
          </SidebarGroupContent>
        </SidebarGroup>

        <SidebarSeparator className="mb-2" />

        {visibleSections.map((section, index) => (
          <Fragment key={section.title}>
            {index > 0 ? <SidebarSeparator /> : null}
            <SidebarGroup>
              <SidebarGroupLabel>{section.title}</SidebarGroupLabel>
              <SidebarGroupContent>
                <SidebarMenu className="space-y-2">
                  {section.items.map((item) => {
                    const active =
                      pathname === item.href ||
                      pathname.startsWith(`${item.href}/`);
                    return (
                      <SidebarMenuItem key={item.href}>
                        <SidebarMenuButton
                          asChild
                          isActive={active}
                          tooltip={item.title}
                          className="data-active:bg-primary data-active:text-primary-foreground"
                        >
                          <Link href={item.href}>
                            <item.icon />
                            <span>{item.title}</span>
                          </Link>
                        </SidebarMenuButton>
                      </SidebarMenuItem>
                    );
                  })}
                </SidebarMenu>
              </SidebarGroupContent>
            </SidebarGroup>
          </Fragment>
        ))}
      </SidebarContent>

      <SidebarFooter>
        <UserNav entityName={entityName} entityKind={entityKind} />
      </SidebarFooter>

      <SidebarRail />
    </Sidebar>
  );
}

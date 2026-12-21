"use client";

import { Avatar, AvatarFallback, AvatarImage } from "@atom/ui/avatar";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "@atom/ui/dropdown-menu";
import { Link, useNavigation } from "@atom/ui/navigation";
import {
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  useSidebar,
} from "@atom/ui/sidebar";
import { useQueryClient } from "@tanstack/react-query";
import { Laptop, LogOut, Moon, Sun, User } from "lucide-react";
import { useTheme } from "next-themes";
import { toast } from "sonner";
import { signOut } from "@/lib/auth/session";

function initials(name: string): string {
  const parts = name.split(/[-_\s]+/).filter(Boolean);
  if (parts.length >= 2) {
    return (parts[0][0] + parts[parts.length - 1][0]).toUpperCase();
  }
  return name.slice(0, 2).toUpperCase();
}

export function UserNav({
  entityName,
  entityKind,
}: {
  entityName: string;
  entityKind?: string;
}) {
  const { isMobile } = useSidebar();
  const { setTheme } = useTheme();
  const { navigate } = useNavigation();
  const queryClient = useQueryClient();

  const abbr = initials(entityName);

  async function logout() {
    try {
      await signOut();
    } catch (caught) {
      toast.error(caught instanceof Error ? caught.message : "Still signed in");
      return;
    }
    navigate("/login", { replace: true });
    // What this caller could read is not the next one's.
    queryClient.clear();
  }

  const avatarBlock = (
    <Avatar className="size-8 rounded-lg">
      <AvatarImage src={undefined} alt={entityName} />
      <AvatarFallback className="rounded-lg bg-tint font-semibold text-link">
        {abbr}
      </AvatarFallback>
    </Avatar>
  );

  const nameBlock = (
    <div className="grid flex-1 text-left text-sm leading-tight">
      <span className="truncate font-semibold text-foreground">
        {entityName}
      </span>
      {entityKind ? (
        <span className="truncate text-xs text-muted-foreground capitalize">
          {entityKind}
        </span>
      ) : null}
    </div>
  );

  return (
    <SidebarMenu>
      <SidebarMenuItem>
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <SidebarMenuButton
              size="lg"
              tooltip={entityName}
              className="data-[state=open]:bg-sidebar-accent data-[state=open]:text-sidebar-accent-foreground"
            >
              {avatarBlock}
              {nameBlock}
            </SidebarMenuButton>
          </DropdownMenuTrigger>
          <DropdownMenuContent
            className="w-56 rounded-lg"
            side={isMobile ? "bottom" : "right"}
            align="end"
            sideOffset={4}
          >
            <DropdownMenuLabel className="p-0 font-normal">
              <div className="flex items-center gap-2 px-1 py-1.5 text-left text-sm">
                {avatarBlock}
                {nameBlock}
              </div>
            </DropdownMenuLabel>
            <DropdownMenuSeparator />
            <DropdownMenuGroup>
              <DropdownMenuItem asChild>
                <Link href="/profile">
                  <User />
                  Profile settings
                </Link>
              </DropdownMenuItem>
              <DropdownMenuSub>
                <DropdownMenuSubTrigger>
                  <Sun className="dark:hidden" />
                  <Moon className="hidden dark:block" />
                  Theme
                </DropdownMenuSubTrigger>
                <DropdownMenuSubContent>
                  <DropdownMenuItem onClick={() => setTheme("light")}>
                    <Sun />
                    Light
                  </DropdownMenuItem>
                  <DropdownMenuItem onClick={() => setTheme("dark")}>
                    <Moon />
                    Dark
                  </DropdownMenuItem>
                  <DropdownMenuItem onClick={() => setTheme("system")}>
                    <Laptop />
                    System
                  </DropdownMenuItem>
                </DropdownMenuSubContent>
              </DropdownMenuSub>
            </DropdownMenuGroup>
            <DropdownMenuSeparator />
            <DropdownMenuItem onClick={logout}>
              <LogOut />
              Log out
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </SidebarMenuItem>
    </SidebarMenu>
  );
}

"use client";

import {
  type NavigateOptions,
  type Navigation,
  NavigationProvider,
} from "@atom/ui/navigation";
import Link from "next/link";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import * as React from "react";

/** Next.js's navigation, for the shared components. */
export function NextNavigation({ children }: { children: React.ReactNode }) {
  const pathname = usePathname();
  const search = useSearchParams();
  const router = useRouter();
  const value = React.useMemo<Navigation>(
    () => ({
      Link,
      pathname,
      search: new URLSearchParams(search),
      navigate: (href: string, { replace, scroll }: NavigateOptions = {}) =>
        replace
          ? router.replace(href, { scroll })
          : router.push(href, { scroll }),
    }),
    [pathname, search, router],
  );
  return <NavigationProvider value={value}>{children}</NavigationProvider>;
}

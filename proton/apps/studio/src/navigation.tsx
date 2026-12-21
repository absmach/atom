import {
  type LinkProps,
  type Navigation,
  NavigationProvider,
} from "@atom/ui/navigation";
import * as React from "react";

/** The page's address is its place in Studio, so that going back works. */
const listeners = new Set<() => void>();

function go(href: string, replace = false) {
  if (replace) history.replaceState(null, "", href);
  else history.pushState(null, "", href);
  for (const tell of listeners) tell();
}

function subscribe(tell: () => void) {
  listeners.add(tell);
  addEventListener("popstate", tell);
  return () => {
    listeners.delete(tell);
    removeEventListener("popstate", tell);
  };
}

function StudioLink({
  href,
  replace,
  scroll: _,
  onClick,
  ...props
}: LinkProps) {
  return (
    <a
      {...props}
      href={href}
      onClick={(e) => {
        onClick?.(e);
        const own = e.button === 0 && !(e.metaKey || e.ctrlKey || e.shiftKey);
        if (e.defaultPrevented || !own || !href.startsWith("/")) return;
        e.preventDefault();
        go(href, replace);
      }}
    />
  );
}

export function StudioNavigation({ children }: { children: React.ReactNode }) {
  const at = React.useSyncExternalStore(
    subscribe,
    () => location.pathname + location.search,
  );
  const value = React.useMemo<Navigation>(() => {
    const url = new URL(at, location.origin);
    return {
      Link: StudioLink,
      pathname: url.pathname,
      search: url.searchParams,
      navigate: (href, options) => go(href, options?.replace),
    };
  }, [at]);
  return <NavigationProvider value={value}>{children}</NavigationProvider>;
}

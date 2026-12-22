import {
  type LinkProps,
  type Navigation,
  NavigationProvider,
} from "@atom/ui/navigation";
import * as React from "react";
import { token } from "./server";
import { keepView, loadView } from "./view";

/** The page's address is its place in Studio, so that going back works. */
const listeners = new Set<() => void>();

function go(href: string, replace = false) {
  if (replace) history.replaceState(null, "", href);
  else history.pushState(null, "", href);
  for (const tell of listeners) tell();
  keepView({ path: location.pathname + location.search });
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

/** Knows how Studio was left before it is first shown, so that it opens like
 * that. A window opened at the start goes back where the last one was. */
export async function goBack() {
  // Without a token Studio asks nothing, and says how to get one.
  if (!token) return;
  const v = await loadView();
  if (location.pathname !== "/" || location.search) return;
  const own = v.path?.startsWith("/") && !v.path.startsWith("//");
  if (own && v.path !== "/") history.replaceState(null, "", v.path);
}

export function StudioNavigation({ children }: { children: React.ReactNode }) {
  const at = React.useSyncExternalStore(
    subscribe,
    () => location.pathname + location.search,
  );
  React.useEffect(() => {
    const back = () => keepView({ path: location.pathname + location.search });
    addEventListener("popstate", back);
    return () => removeEventListener("popstate", back);
  }, []);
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

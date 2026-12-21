import {
  type LinkProps,
  type Navigation,
  NavigationProvider,
} from "@atom/ui/navigation";
import * as React from "react";
import {
  Link as RouterLink,
  useLocation,
  useNavigate,
  useSearchParams,
} from "react-router";

/** React Router's navigation, for the shared components and the pages. */
export function RouterNavigation({ children }: { children: React.ReactNode }) {
  const { pathname } = useLocation();
  const [search] = useSearchParams();
  const go = useNavigate();
  const value = React.useMemo<Navigation>(
    () => ({
      Link,
      pathname,
      search,
      navigate: (href, { replace, scroll } = {}) =>
        void go(href, { replace, preventScrollReset: scroll === false }),
    }),
    [pathname, search, go],
  );
  return <NavigationProvider value={value}>{children}</NavigationProvider>;
}

function Link({ href, scroll, ...props }: LinkProps) {
  return (
    <RouterLink to={href} preventScrollReset={scroll === false} {...props} />
  );
}

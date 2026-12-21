import type { ReactNode } from "react";
import { type Navigation, NavigationProvider } from "./navigation";

/** A page at `pathname`, for tests: links are plain, and `navigate` is told. */
export function TestNavigation({
  pathname = "/",
  search = "",
  navigate = () => {},
  children,
}: {
  pathname?: string;
  search?: string;
  navigate?: Navigation["navigate"];
  children: ReactNode;
}) {
  return (
    <NavigationProvider
      value={{
        Link: ({ replace, scroll, ...props }) => <a {...props} />,
        pathname,
        search: new URLSearchParams(search),
        navigate,
      }}
    >
      {children}
    </NavigationProvider>
  );
}

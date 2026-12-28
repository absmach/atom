import { Button } from "@atom/ui/button";
import * as React from "react";
import {
  Outlet,
  ScrollRestoration,
  useMatches,
  useNavigationType,
  useRouteError,
} from "react-router";
import { RouterNavigation } from "@/components/app-shell/router-navigation";

/** What every page has: its title in the tab, and a way to the others. */
export function Page() {
  const handle = useMatches().at(-1)?.handle as { title?: string } | undefined;
  const title = handle?.title;
  React.useEffect(() => {
    document.title = title ? `${title} | Atom` : "Atom";
  }, [title]);
  return (
    <RouterNavigation>
      <Outlet />
      <ScrollRestoration />
    </RouterNavigation>
  );
}

/** A page's code did not come: Atom was upgraded since, or the network failed.
 * The browser does not ask for it again until everything is loaded anew. */
export class NoCode extends Error {}

/** A page that broke, or whose code did not come. */
export function PageError() {
  const error = useRouteError();
  // The first page after a load is a "POP", so this never goes round.
  const anew = useNavigationType() !== "POP" && error instanceof NoCode;
  React.useEffect(() => {
    if (anew) window.location.reload();
  }, [anew]);
  if (anew) return null;
  return (
    <div className="flex min-h-[60vh] flex-col items-center justify-center gap-4 text-center">
      <h2 className="text-xl font-semibold">Something went wrong</h2>
      <p className="text-sm text-muted-foreground">
        {error instanceof Error
          ? error.message
          : "An unexpected error occurred."}
      </p>
      <Button variant="outline" onClick={() => window.location.reload()}>
        Load the page again
      </Button>
    </div>
  );
}

import { useQuery, useQueryClient } from "@tanstack/react-query";
import * as React from "react";
import { Navigate, Outlet, useLocation } from "react-router";
import { AppShell } from "@/components/app-shell/app-shell";
import { ViewingBar, ViewingEnded } from "@/components/app-shell/viewing-bar";
import { LoadProblem } from "@/components/load-problem";
import { signInPath } from "@/lib/auth/after-sign-in";
import {
  followViewing,
  onSessionEnd,
  openSession,
  type Session,
  viewingEnded,
} from "@/lib/auth/session";
import { graphqlClient, isForbiddenError } from "@/lib/graphql/client";

type Caller = { session: Session; name: string; kind?: string };

const CALLER_QUERY = `query Caller($id: ID!) { entity(id: $id) { name kind } }`;
const CALLER_KEY = ["caller"];

/** A person viewed as may not read even themselves: ending it goes on. */
type Refused = { session: Session; refused: Error };

async function openCaller(): Promise<Caller | Refused | null> {
  const session = await openSession();
  if (!session) return null;
  try {
    const { entity } = await graphqlClient<{
      entity: { name: string; kind: string };
    }>({ query: CALLER_QUERY, variables: { id: session.entityId } });
    return { session, ...entity };
  } catch (refused) {
    if (!session.viewer) throw refused;
    return { session, refused: refused as Error };
  }
}

const CallerContext = React.createContext<Caller | null>(null);

/** Who is signed in. */
export function useCaller() {
  const caller = React.useContext(CallerContext);
  if (!caller) throw new Error("only the console's own pages have a caller");
  return caller;
}

/** The pages for whoever is signed in; anyone else signs in first. */
export function Console() {
  const queryClient = useQueryClient();
  const { pathname, search } = useLocation();
  const caller = useQuery({
    queryKey: CALLER_KEY,
    queryFn: openCaller,
    staleTime: Number.POSITIVE_INFINITY,
  });

  React.useEffect(
    () => onSessionEnd(() => queryClient.setQueryData(CALLER_KEY, null)),
    [queryClient],
  );

  React.useEffect(followViewing, []);

  if (caller.data === null && viewingEnded()) return <ViewingEnded />;
  if (caller.data === null)
    return <Navigate to={signInPath(pathname + search)} replace />;
  if (caller.data && !("refused" in caller.data))
    return (
      <CallerContext.Provider value={caller.data}>
        <AppShell caller={caller.data}>
          <Outlet />
        </AppShell>
      </CallerContext.Provider>
    );
  // Atom out of reach is no reason to sign in again.
  const problem = caller.data?.refused ?? caller.error;
  if (problem)
    return (
      <>
        {caller.data?.session.viewer ? (
          <ViewingBar
            name={caller.data.session.viewer.as}
            until={caller.data.session.expiresAt}
          />
        ) : null}
        <main className="mx-auto w-full max-w-lg p-8">
          {caller.data?.session.viewer && isForbiddenError(problem) ? (
            <p className="text-center text-sm text-muted-foreground">
              {caller.data.session.viewer.as} may not open the console. Open the
              app in this browser to see what they see.
            </p>
          ) : (
            <LoadProblem
              what="The console"
              error={problem}
              retry={() => void caller.refetch()}
            />
          )}
        </main>
      </>
    );
  return null;
}

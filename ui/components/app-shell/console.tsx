import { useQuery, useQueryClient } from "@tanstack/react-query";
import * as React from "react";
import { Navigate, Outlet, useLocation } from "react-router";
import { AppShell } from "@/components/app-shell/app-shell";
import { LoadProblem } from "@/components/load-problem";
import { signInPath } from "@/lib/auth/after-sign-in";
import { onSessionEnd, openSession, type Session } from "@/lib/auth/session";
import { graphqlClient } from "@/lib/graphql/client";

type Caller = { session: Session; name: string; kind?: string };

const CALLER_QUERY = `query Caller($id: ID!) { entity(id: $id) { name kind } }`;
const CALLER_KEY = ["caller"];

async function openCaller(): Promise<Caller | null> {
  const session = await openSession();
  if (!session) return null;
  const { entity } = await graphqlClient<{
    entity: { name: string; kind: string };
  }>({ query: CALLER_QUERY, variables: { id: session.entityId } });
  return { session, ...entity };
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

  if (caller.data === null)
    return <Navigate to={signInPath(pathname + search)} replace />;
  if (caller.data)
    return (
      <CallerContext.Provider value={caller.data}>
        <AppShell caller={caller.data}>
          <Outlet />
        </AppShell>
      </CallerContext.Provider>
    );
  // Atom out of reach is no reason to sign in again.
  if (caller.error)
    return (
      <main className="mx-auto w-full max-w-lg p-8">
        <LoadProblem
          what="The console"
          error={caller.error}
          retry={() => void caller.refetch()}
        />
      </main>
    );
  return null;
}

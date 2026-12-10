import { ATOM_UI_FORBIDDEN } from "@/lib/auth/constants";
import { fetchGraphqlRaw, getGraphqlEndpoint } from "@/lib/graphql/client";

export async function checkAtomUiAccess(token: string) {
  const { data, errors } = await fetchGraphqlRaw<{ atomUiAccess: boolean }>(
    getGraphqlEndpoint(),
    {
      method: "POST",
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${token}`,
      },
      body: JSON.stringify({ query: "query AtomUiAccess { atomUiAccess }" }),
      cache: "no-store",
      signal: AbortSignal.timeout(5_000),
    },
  );

  const code = errors[0]?.extensions?.code;
  if (code === "UNAUTHENTICATED") return 401;
  if (code === "FORBIDDEN" || data?.atomUiAccess === false) return 403;
  return errors.length === 0 && data?.atomUiAccess === true ? 200 : 503;
}

export function atomUiAccessMessage(status: 401 | 403 | 503) {
  if (status === 403) return ATOM_UI_FORBIDDEN;
  if (status === 401) return "Your session has expired. Please sign in again.";
  return "Unable to verify Atom sign-in permissions. Please try again.";
}

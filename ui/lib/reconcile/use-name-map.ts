import { useQuery } from "@tanstack/react-query";
import { graphqlClient } from "@/lib/graphql/client";

const TENANT_Q = `query ResolveTenant($id: ID!) { tenant(id: $id) { name } }`;
const ENTITY_Q = `query ResolveEntity($id: ID!) { entity(id: $id) { name } }`;
const PROFILE_Q = `query ResolveProfile($id: ID!) { profile(id: $id) { displayName } }`;

export type NameSpec = {
  tenantIds?: string[];
  entityIds?: string[];
  profileIds?: string[];
};

function uniq(ids?: string[]): string[] {
  return [...new Set((ids ?? []).filter(Boolean))];
}

async function fetchNames(spec: NameSpec): Promise<Map<string, string>> {
  const map = new Map<string, string>();
  const tasks: Promise<void>[] = [];

  function add<T>(
    ids: string[],
    query: string,
    pick: (d: T) => string | null | undefined,
  ) {
    for (const id of ids) {
      tasks.push(
        graphqlClient<T>({ query, variables: { id } })
          .then((d) => {
            const n = pick(d);
            if (n) map.set(id, n);
          })
          .catch(() => {}),
      );
    }
  }

  add<{ tenant: { name: string } | null }>(
    uniq(spec.tenantIds),
    TENANT_Q,
    (d) => d.tenant?.name,
  );
  add<{ entity: { name: string } | null }>(
    uniq(spec.entityIds),
    ENTITY_Q,
    (d) => d.entity?.name,
  );
  add<{ profile: { displayName: string } | null }>(
    uniq(spec.profileIds),
    PROFILE_Q,
    (d) => d.profile?.displayName,
  );

  await Promise.all(tasks);
  return map;
}

const EMPTY_MAP = new Map<string, string>();

export function useNameMap(spec: NameSpec): Map<string, string> {
  const tenantIds = uniq(spec.tenantIds);
  const entityIds = uniq(spec.entityIds);
  const profileIds = uniq(spec.profileIds);

  const total = tenantIds.length + entityIds.length + profileIds.length;

  const { data } = useQuery({
    queryKey: [
      "name-map",
      tenantIds.slice().sort(),
      entityIds.slice().sort(),
      profileIds.slice().sort(),
    ],
    queryFn: () => fetchNames(spec),
    enabled: total > 0,
    staleTime: 60_000,
    placeholderData: (prev) => prev,
  });

  return data ?? EMPTY_MAP;
}

export function extractIds(
  resourceKey: string,
  rows: Record<string, unknown>[],
): NameSpec {
  const tenantIds: string[] = [];
  const entityIds: string[] = [];
  const profileIds: string[] = [];

  for (const row of rows) {
    const str = (v: unknown) => (v && typeof v === "string" ? v : undefined);

    if (str(row.tenantId)) tenantIds.push(row.tenantId as string);

    if (resourceKey === "entities") {
      if (str(row.profileId)) profileIds.push(row.profileId as string);
    }
  }

  return { tenantIds, entityIds, profileIds };
}

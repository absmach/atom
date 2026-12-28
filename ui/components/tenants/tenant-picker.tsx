"use client";

import { AsyncCombobox, type ComboOption } from "@atom/ui/async-combobox";
import type * as React from "react";
import { graphqlClient } from "@/lib/graphql/client";

const PAGE = 50;

const TENANTS_QUERY = `
  query TenantPicker($id: ID, $q: String, $limit: Int, $offset: Int) {
    tenants(id: $id, q: $q, order: name, dir: asc, limit: $limit, offset: $offset) {
      items { id name alias }
    }
  }
`;

type Tenants = {
  tenants: { items: { id: string; name: string; alias: string | null }[] };
};

async function tenants(
  variables: { id?: string; q?: string; limit: number; offset: number },
  signal?: AbortSignal,
): Promise<ComboOption[]> {
  const { tenants } = await graphqlClient<Tenants>({
    query: TENANTS_QUERY,
    variables,
    signal,
  });
  return tenants.items.map(({ id, name, alias }) => ({
    value: id,
    label: name,
    detail: alias ?? undefined,
  }));
}

/** The first of the tenants that the caller may read. */
export const firstTenants = (limit: number, signal?: AbortSignal) =>
  tenants({ limit, offset: 0 }, signal);

/** The name of one tenant, if the caller may read it. */
export async function tenantOption(id: string, signal?: AbortSignal) {
  return (await tenants({ id, limit: 1, offset: 0 }, signal))[0] ?? null;
}

/** Picks a tenant by its name, out of however many there are. */
export function TenantPicker(
  props: Pick<
    React.ComponentProps<typeof AsyncCombobox>,
    | "value"
    | "onChange"
    | "onSelectedChange"
    | "first"
    | "trigger"
    | "content"
    | "className"
    | "id"
    | "placeholder"
    | "aria-labelledby"
  >,
) {
  return (
    <AsyncCombobox
      {...props}
      queryKey={["tenant-picker"]}
      searchPlaceholder="Find a tenant"
      emptyText="No tenant is called that."
      fetchPage={async ({ search, offset, signal }) => {
        const q = search.trim() || undefined;
        const items = await tenants({ q, limit: PAGE, offset }, signal);
        return {
          items,
          nextOffset: items.length === PAGE ? offset + PAGE : null,
        };
      }}
      fetchSelected={({ value, signal }) => tenantOption(value, signal)}
    />
  );
}

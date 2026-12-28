import type {
  CrudFilter,
  CrudResource,
  CrudSortOption,
} from "@/lib/crud/resources";
import { graphqlClient } from "@/lib/graphql/client";

const DEFAULT_LIMIT = 20;

export type Row = Record<string, unknown>;

export type CrudList = {
  page: number;
  limit: number;
  variables: Record<string, unknown>;
  /** The filters the page offers: none for the tenant when it is fixed. */
  filters: CrudFilter[] | undefined;
  /**
   * Which of the table's own filters the query resolves. The table narrows the
   * page it has by the others, and needs to know the difference so that its
   * footer does not report the whole total beside fewer rows.
   */
  serverFilters: { search: boolean; status: boolean };
  /** The tombstone columns only carry data in the deleted view. */
  showDeletedColumns: boolean;
};

/** What the address asks of `resource`'s list, within `tenantId` if set. */
export function crudList(
  resource: CrudResource,
  search: URLSearchParams,
  tenantId: string | null,
): CrudList {
  const param = (key: string) => search.get(`${resource.key}.${key}`)?.trim();
  const chosen = (key: string) => {
    const value = param(key);
    return value && value !== "all" ? value : undefined;
  };
  const atLeastOne = (key: string, otherwise: number) =>
    Math.max(1, Number(param(key)) || otherwise);

  const page = atLeastOne("page", 1);
  const limit = atLeastOne("limit", DEFAULT_LIMIT);
  const tenant = (resource.tenantFilter && tenantId) || undefined;
  const filters = tenant
    ? resource.filters?.filter((filter) => filter.variable !== "tenantId")
    : resource.filters;
  const serverFilters = {
    search: resource.listQuery.includes("$q"),
    status: resource.listQuery.includes("$status"),
  };

  const variables: Record<string, unknown> = {
    limit,
    offset: (page - 1) * limit,
  };
  const sort = selectedSort(resource.sortOptions, param("order"), param("dir"));
  if (sort) Object.assign(variables, sort);
  if (tenant) variables.tenantId = tenant;
  for (const filter of filters ?? []) {
    const value = chosen(filter.key);
    if (value) variables[filter.variable ?? filter.key] = value;
  }
  const q = param("q");
  if (q && serverFilters.search) variables.q = q;
  const status = chosen("status");
  if (status && serverFilters.status) variables.status = status;

  return {
    page,
    limit,
    variables,
    filters,
    serverFilters,
    showDeletedColumns: param("deleted") === "deleted",
  };
}

/** One page of `resource`, and how many rows there are in all. */
export async function fetchCrudRows(
  resource: CrudResource,
  { variables, page, limit }: CrudList,
  signal?: AbortSignal,
): Promise<{ rows: Row[]; total: number }> {
  const data = await graphqlClient<
    Record<string, Row[] | { items: Row[]; total: number } | null>
  >({ query: resource.listQuery, variables, signal });
  const payload = data[resource.queryName];
  // Some lists come whole.
  if (Array.isArray(payload)) {
    const start = (page - 1) * limit;
    return {
      rows: payload.slice(start, start + limit),
      total: payload.length,
    };
  }
  const rows = payload?.items ?? [];
  return { rows, total: payload?.total ?? rows.length };
}

function selectedSort(
  options: CrudSortOption[] | undefined,
  order: string | undefined,
  dir: string | undefined,
) {
  if (!options?.length) return null;
  const by =
    options.find((option) => option.value === order)?.value ?? "created_at";
  const usual = by === "created_at" || by === "updated_at" ? "desc" : "asc";
  return { order: by, dir: dir === "asc" || dir === "desc" ? dir : usual };
}

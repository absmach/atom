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
  /** The tenant the filters' options are of. */
  optionsTenant: string | undefined;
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
    optionsTenant:
      tenant ?? (resource.tenantFilter ? chosen("tenantId") : undefined),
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

type Option = { label: string; value: string };

/** What each filter that asks Atom for its options may be set to. */
export async function fetchFilterOptions(
  filters: CrudFilter[],
  tenantId: string | undefined,
  signal?: AbortSignal,
): Promise<{ options: Record<string, Option[]>; error: Error | null }> {
  const options: Record<string, Option[]> = {};
  let error: Error | null = null;
  await Promise.all(
    filters.map(async (filter) => {
      if (!filter.optionsQuery || !filter.optionsQueryName) return;
      try {
        const data = await graphqlClient<Record<string, unknown>>({
          query: filter.optionsQuery,
          variables:
            tenantId && filter.scopeOptionsByTenant ? { tenantId } : {},
          signal,
        });
        options[filter.key] = optionsFrom(
          data[filter.optionsQueryName],
          filter,
        );
      } catch (caught) {
        error ??=
          caught instanceof Error
            ? caught
            : new Error("Filter options request failed");
      }
    }),
  );
  return { options, error };
}

/** `filters` with the options asked for, and always with the one chosen. */
export function withOptions(
  filters: CrudFilter[] | undefined,
  options: Record<string, Option[]>,
  resource: CrudResource,
  search: URLSearchParams,
) {
  return filters?.map((filter) => {
    if (!filter.optionsQuery) return filter;
    const known = options[filter.key];
    const chosen = search.get(`${resource.key}.${filter.key}`);
    const missing =
      chosen &&
      chosen !== "all" &&
      !known?.some((option) => option.value === chosen);
    if (!missing) return known ? { ...filter, options: known } : filter;
    const label = filter.optionValueKey ? chosen : titled(chosen);
    return {
      ...filter,
      options: byLabel([...(known ?? []), { label, value: chosen }]),
    };
  });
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

function optionsFrom(payload: unknown, filter: CrudFilter) {
  const raw = Array.isArray(payload)
    ? payload
    : isRecord(payload) && Array.isArray(payload.items)
      ? payload.items
      : [];
  const byValue = new Map<string, Option>();
  for (const entry of raw) {
    const option = optionFrom(entry, filter);
    if (option) byValue.set(option.value, option);
  }
  return byLabel([...byValue.values()]);
}

function optionFrom(entry: unknown, filter: CrudFilter): Option | null {
  if (typeof entry === "string") {
    const value = entry.trim();
    return value ? { label: titled(value), value } : null;
  }
  if (!isRecord(entry)) return null;
  const text = (value: unknown) =>
    typeof value === "string" ? value.trim() : "";
  const value = text(entry[filter.optionValueKey ?? "value"]);
  if (!value) return null;
  const label = text(
    entry[filter.optionLabelKey ?? "label"] ?? entry.name ?? entry.label,
  );
  return { label: label || value, value };
}

function byLabel(options: Option[]) {
  return options.sort((a, b) => a.label.localeCompare(b.label));
}

function titled(value: string) {
  return value
    .split(/[\s_-]+/)
    .filter(Boolean)
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(" ");
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

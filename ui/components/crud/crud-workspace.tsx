"use client";

import { useNavigation } from "@atom/ui/navigation";
import { PageHeader } from "@atom/ui/page-header";
import { useQuery } from "@tanstack/react-query";
import { sectionOf } from "@/components/app-shell/navigation";
import { useTenant } from "@/components/app-shell/tenant-provider";
import { CrudTable } from "@/components/crud/crud-table";
import { CrudTableLoading } from "@/components/crud/crud-table-loading";
import { LoadProblem } from "@/components/load-problem";
import {
  crudList,
  fetchCrudRows,
  fetchFilterOptions,
  withOptions,
} from "@/lib/crud/list";
import { requireResource } from "@/lib/crud/resources";
import { isForbiddenError } from "@/lib/graphql/client";
import { tenantQueryValue } from "@/lib/tenant/context";

/**
 * A resource's list, as the address asks for it: within `tenantId` when the
 * page is about one tenant, else within the tenant selected.
 */
export function CrudWorkspace({
  resourceKey,
  tenantId,
}: {
  resourceKey: string;
  tenantId?: string;
}) {
  const resource = requireResource(resourceKey);
  const { search } = useNavigation();
  const { selection } = useTenant();
  const tenant = tenantId ?? tenantQueryValue(selection);
  const list = crudList(resource, search, tenant);

  const rows = useQuery({
    queryKey: ["crud", resourceKey, tenant, list.variables],
    queryFn: ({ signal }) => fetchCrudRows(resource, list, signal),
    // The page before stays until the next one is there, within one tenant.
    placeholderData: (previous, query) =>
      query?.queryKey[1] === resourceKey && query.queryKey[2] === tenant
        ? previous
        : undefined,
  });
  const asking = list.filters?.filter((filter) => filter.optionsQuery) ?? [];
  const options = useQuery({
    queryKey: [
      "crud-options",
      resourceKey,
      list.optionsTenant,
      asking.map((filter) => filter.key),
    ],
    queryFn: ({ signal }) =>
      fetchFilterOptions(asking, list.optionsTenant, signal),
    enabled: asking.length > 0,
  });

  return (
    <section className="grid gap-4">
      <PageHeader
        eyebrow={sectionOf(resource.route)}
        title={resource.title}
        description={resource.description}
      />
      {rows.error ? (
        <LoadProblem
          what={resource.title}
          error={rows.error}
          retry={() => void rows.refetch()}
        />
      ) : null}
      {options.data?.error && !isForbiddenError(rows.error) ? (
        <LoadProblem what="Filter options" error={options.data.error} />
      ) : null}
      {rows.data ? (
        <CrudTable
          filters={withOptions(
            list.filters,
            options.data?.options ?? {},
            resource,
            search,
          )}
          limit={list.limit}
          page={list.page}
          resourceKey={resourceKey}
          rows={rows.data.rows}
          serverFilters={list.serverFilters}
          showDeletedColumns={list.showDeletedColumns}
          sortOptions={resource.sortOptions}
          total={rows.data.total}
        />
      ) : rows.isPending ? (
        <CrudTableLoading resource={resource} />
      ) : null}
    </section>
  );
}

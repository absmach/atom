"use client";

import { useNavigation } from "@atom/ui/navigation";
import { PageHeader } from "@atom/ui/page-header";
import { useQuery } from "@tanstack/react-query";
import { ApiEndpointsLoading } from "@/components/endpoints/api-endpoints-loading";
import { ApiEndpointsTable } from "@/components/endpoints/api-endpoints-table";
import { LoadProblem } from "@/components/load-problem";
import { graphqlClient } from "@/lib/graphql/client";

const LIMIT = 50;

export type ApiEndpointRow = {
  id: string;
  tenantId: string | null;
  key: string;
  name: string;
  description: string | null;
  method: string;
  path: string;
  operationKind: string;
  graphql: string;
  authMode: string;
  serviceEntityId: string | null;
  variablesMapping: unknown;
  requestSchema: unknown;
  responseMapping: unknown;
  status: string;
  createdBy: string | null;
  updatedBy: string | null;
  createdAt: string;
  updatedAt: string;
};

const ENDPOINTS_QUERY = `
  query ApiEndpoints($limit: Int, $offset: Int) {
    apiEndpoints(limit: $limit, offset: $offset) {
      total
      items {
        id tenantId key name description method path operationKind graphql
        authMode serviceEntityId variablesMapping requestSchema responseMapping
        status createdBy updatedBy createdAt updatedAt
      }
    }
  }
`;

export function ApiEndpointsWorkspace() {
  const { search } = useNavigation();
  const page = Math.max(1, Number(search.get("endpoints.page")) || 1);
  const { data, error, isPlaceholderData, refetch } = useQuery({
    queryKey: ["api-endpoints", page],
    queryFn: async ({ signal }) => {
      const { apiEndpoints } = await graphqlClient<{
        apiEndpoints: { items: ApiEndpointRow[]; total: number };
      }>({
        query: ENDPOINTS_QUERY,
        variables: { limit: LIMIT, offset: (page - 1) * LIMIT },
        signal,
      });
      return apiEndpoints;
    },
    placeholderData: (previous) => previous,
  });

  return (
    <section className="grid gap-4">
      <PageHeader
        title="API Endpoints"
        description="Custom HTTP routes backed by Atom GraphQL operations, request validation, response mapping, and execution auth controls."
      />
      {error ? (
        <LoadProblem
          what="API endpoints"
          error={error}
          retry={() => void refetch()}
        />
      ) : null}
      {data ? (
        <ApiEndpointsTable
          busy={isPlaceholderData}
          limit={LIMIT}
          page={page}
          rows={data.items}
          total={data.total}
        />
      ) : error ? null : (
        <ApiEndpointsLoading />
      )}
    </section>
  );
}

import { type Caller, recordsOver } from "@atom/records/client";
import type { AppModels } from "@atom/records/model";
import { useQuery } from "@tanstack/react-query";
import * as React from "react";
import { useTenant } from "@/components/app-shell/tenant-provider";
import { firstTenants } from "@/components/tenants/tenant-picker";
import { atomFetch } from "@/lib/auth/session";
import { tenantQueryValue } from "@/lib/tenant/context";

/** The app that Atom runs: its models, and its records in one tenant. That is
 * the tenant picked, or the only one there is. */
export function useApp(caller?: Caller) {
  const picked = tenantQueryValue(useTenant().selection);
  const two = useQuery({
    queryKey: ["tenant-picker", "two"],
    queryFn: ({ signal }) => firstTenants(2, signal),
    enabled: !picked,
    staleTime: 60_000,
  });
  const only = two.data?.length === 1 ? two.data[0].value : null;
  const tenantId = picked ?? only;
  const client = React.useMemo(
    () =>
      recordsOver(
        "atom",
        tenantId,
        (path, init) => atomFetch(`/app/${path}`, init),
        caller,
      ),
    [tenantId, caller],
  );
  const { data, error } = useQuery({
    queryKey: ["app-models"],
    queryFn: ({ signal }) => client.request<AppModels>("models", { signal }),
    staleTime: 60_000,
  });
  return {
    client,
    tenantId,
    error,
    /** Every model that a record may refer to. */
    all: data?.items ?? [],
    /** The app's own; undefined until Atom has said. */
    own:
      two.isLoading || !data
        ? undefined
        : data.items.filter((m) => !m.built_in),
  };
}

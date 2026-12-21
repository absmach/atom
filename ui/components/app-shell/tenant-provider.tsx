"use client";

import * as React from "react";
import {
  GLOBAL_TENANT,
  TENANT_COOKIE,
  type TenantSelection,
} from "@/lib/tenant/context";

const GLOBAL_OPTION: TenantSelection = { id: GLOBAL_TENANT, name: "Global" };

type TenantCtx = {
  selection: TenantSelection;
  setTenant: (next: TenantSelection) => void;
};

export const TenantContext = React.createContext<TenantCtx>({
  selection: GLOBAL_OPTION,
  setTenant: () => {},
});

export function useTenant() {
  return React.useContext(TenantContext);
}

/** The tenant picked last; the switcher finds its name once tenants load. */
function remembered(): TenantSelection {
  const id = document.cookie
    .split("; ")
    .find((row) => row.startsWith(`${TENANT_COOKIE}=`))
    ?.split("=")[1];
  return id && id !== GLOBAL_TENANT ? { id, name: id } : GLOBAL_OPTION;
}

export function TenantProvider({ children }: { children: React.ReactNode }) {
  const [selection, setSelection] = React.useState(remembered);

  const setTenant = React.useCallback((next: TenantSelection) => {
    setSelection(next);
    // biome-ignore lint/suspicious/noDocumentCookie: non-sensitive tenant context kept for the next visit.
    document.cookie = `${TENANT_COOKIE}=${next.id}; path=/; sameSite=lax`;
  }, []);

  const value = React.useMemo(
    () => ({ selection, setTenant }),
    [selection, setTenant],
  );

  return (
    <TenantContext.Provider value={value}>{children}</TenantContext.Provider>
  );
}

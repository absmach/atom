"use client";

import { DatabasePage } from "@atom/database";
import {
  type DatabaseContextValue,
  DatabaseProvider,
} from "@atom/database/client";
import * as React from "react";
import { useTenant } from "@/components/app-shell/tenant-provider";
import { atomDatabase } from "@/lib/database";
import { GLOBAL_TENANT } from "@/lib/tenant/context";

/** Atom's own database, for the pages about it. */
export function ConsoleDatabaseProvider({
  children,
}: {
  children: React.ReactNode;
}) {
  const { selection } = useTenant();
  const value = React.useMemo<DatabaseContextValue>(
    () => ({
      client: atomDatabase,
      path: "/database",
      accessPath: "/access",
      tenant: selection.id === GLOBAL_TENANT ? null : selection,
      onChange: "It is recorded in the audit trail as yours.",
    }),
    [selection],
  );
  return <DatabaseProvider value={value}>{children}</DatabaseProvider>;
}

export function ConsoleDatabase() {
  return (
    <ConsoleDatabaseProvider>
      <DatabasePage className="-mx-4 -mt-4 -mb-12 h-[calc(100svh-3rem)] border-t sm:-mx-6 lg:-mx-8" />
    </ConsoleDatabaseProvider>
  );
}

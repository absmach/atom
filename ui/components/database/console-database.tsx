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

/** The explorer on Atom's own database. */
export function ConsoleDatabase() {
  const { selection } = useTenant();
  const value = React.useMemo<DatabaseContextValue>(
    () => ({
      client: atomDatabase,
      path: "/database",
      tenant: selection.id === GLOBAL_TENANT ? null : selection,
    }),
    [selection],
  );
  return (
    <DatabaseProvider value={value}>
      <DatabasePage />
    </DatabaseProvider>
  );
}

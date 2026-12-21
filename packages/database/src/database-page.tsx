"use client";

import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { cn } from "@atom/ui/cn";
import { useNavigation } from "@atom/ui/navigation";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { useQuery } from "@tanstack/react-query";
import * as React from "react";
import { DatabaseError, tableHref, useDatabase } from "./client";
import type { Catalog, DbTable, SeenAs, View } from "./sql";
import { TableList } from "./table-list";
import { TableView } from "./table-view";

export function DatabasePage({
  className,
  aside,
  page,
  tools,
}: {
  className?: string;
  /** Below the tables: other pages about the database. */
  aside?: React.ReactNode;
  /** One of those pages, in place of a table. */
  page?: React.ReactNode;
  /** What else may be done with a table. */
  tools?: (table: DbTable) => React.ReactNode;
}) {
  // The address names a table and a value to look for, never SQL: a link
  // from elsewhere must not run any.
  const { search: params, navigate } = useNavigation();
  const { client, path } = useDatabase();
  // Kept while going from table to table, and gone with the page.
  const [seen, setSeen] = React.useState<SeenAs | null>(null);
  const { data, error } = useQuery({
    queryKey: ["database", client.id],
    queryFn: ({ signal }) => client.request<Catalog>("", { signal }),
    retry: false,
    staleTime: 60_000,
  });

  if (error && !data) return <Unavailable error={error} />;
  if (!data) return null;
  const wanted = params.get("table");
  const table =
    data.items.find((t) => t.name === wanted) ??
    data.items.find((t) => t.app) ??
    data.items[0];
  if (!table) {
    return (
      <Alert>
        <AlertTitle>No tables</AlertTitle>
        <AlertDescription>The database is empty.</AlertDescription>
      </Alert>
    );
  }
  const column = params.get("column");
  const value = params.get("value");
  const only: View["only"] =
    column !== null && value !== null && table.name === wanted
      ? { column, value }
      : undefined;

  return (
    <div className={cn("flex h-full bg-card", className)}>
      <TableList tables={data.items} current={page ? null : table}>
        {aside}
      </TableList>
      <div className="flex min-w-0 grow flex-col">
        <div className="p-3 pb-0 md:hidden">
          <Select
            value={table.name}
            onValueChange={(name) => navigate(tableHref(path, name))}
          >
            <SelectTrigger aria-label="Table" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {data.items.map((t) => (
                <SelectItem key={t.name} value={t.name}>
                  {t.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        {page ?? (
          <TableView
            key={`${table.name} ${only?.column} ${only?.value} ${seen?.caller.id} ${seen?.tenant?.id}`}
            catalog={data}
            table={table}
            only={only}
            seen={seen}
            onSee={setSeen}
            tools={tools?.(table)}
          />
        )}
      </div>
    </div>
  );
}

function Unavailable({ error }: { error: Error }) {
  const status = error instanceof DatabaseError ? error.status : 0;
  if (status === 403) {
    return (
      <Alert>
        <AlertTitle>For platform administrators</AlertTitle>
        <AlertDescription>
          SQL sees the records of every tenant, so only who runs the platform
          may use it. App data shows the records you may read.
        </AlertDescription>
      </Alert>
    );
  }
  return (
    <Alert variant={status === 404 ? "default" : "destructive"}>
      <AlertTitle>The database is not available here</AlertTitle>
      <AlertDescription>{error.message}</AlertDescription>
    </Alert>
  );
}

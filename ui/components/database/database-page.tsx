"use client";

import { useQuery } from "@tanstack/react-query";
import { useRouter, useSearchParams } from "next/navigation";
import * as React from "react";
import { TableList } from "@/components/database/table-list";
import { TableView } from "@/components/database/table-view";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  type Catalog,
  DatabaseError,
  databaseRequest,
  type SeenAs,
  type View,
} from "@/lib/database";

export function DatabasePage() {
  // The address names a table and a value to look for, never SQL: a link
  // from elsewhere must not run any.
  const params = useSearchParams();
  const router = useRouter();
  // Kept while going from table to table, and gone with the page.
  const [seen, setSeen] = React.useState<SeenAs | null>(null);
  const { data, error } = useQuery({
    queryKey: ["database"],
    queryFn: ({ signal }) => databaseRequest<Catalog>("", { signal }),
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
    <div className="-mx-4 -mt-2 -mb-8 flex h-[calc(100svh-3rem)] border-t bg-card sm:-mx-6 lg:-mx-8">
      <TableList tables={data.items} current={table} />
      <div className="flex min-w-0 grow flex-col">
        <div className="p-3 pb-0 md:hidden">
          <Select
            value={table.name}
            onValueChange={(name) =>
              router.push(`/database?table=${encodeURIComponent(name)}`)
            }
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
        <TableView
          key={`${table.name} ${only?.column} ${only?.value} ${seen?.caller.id} ${seen?.tenant?.id}`}
          catalog={data}
          table={table}
          only={only}
          seen={seen}
          onSee={setSeen}
        />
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

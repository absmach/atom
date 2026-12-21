"use client";

import { Button } from "@atom/ui/button";
import { Link } from "@atom/ui/navigation";
import { useQuery } from "@tanstack/react-query";
import { Pencil, ShieldQuestion, Trash2, X } from "lucide-react";
import { accessHref, tableHref, useDatabase } from "./client";
import {
  asCaller,
  type Catalog,
  type DbTable,
  deleteSql,
  incoming,
  incomingSql,
  type Page,
  type Row,
  referenceOf,
  type SeenAs,
  updateSql,
} from "./sql";
import { Value } from "./value";

/** A row in full: its values, what names it, and the SQL to change it. */
export function RecordPanel({
  catalog,
  table,
  page,
  row,
  whole,
  seen,
  onSql,
  onClose,
}: {
  catalog: Catalog;
  table: DbTable;
  page: Page;
  row: Row;
  /** It is a whole row of `table`. */
  whole: boolean;
  /** Through these eyes there is nothing to change. */
  seen: SeenAs | null;
  /** Put SQL in the editor, for the person to finish and run. */
  onSql: (sql: string) => void;
  onClose: () => void;
}) {
  const { dialect, items } = catalog;
  const { accessPath } = useDatabase();
  const editable = whole && !seen;
  const remove = editable && deleteSql(table, page, row, dialect);
  const id = whole ? row[page.columns.indexOf("id")] : null;

  return (
    <aside
      aria-label="Record"
      className="absolute inset-y-0 right-0 z-20 flex w-80 shrink-0 flex-col gap-4 overflow-y-auto border-l bg-background p-4 lg:static"
    >
      <div className="flex items-center gap-1">
        <h2 className="grow font-semibold">
          {whole ? "Record" : "Row of the result"}
        </h2>
        {accessPath && id && table.model ? (
          <Button size="icon-sm" variant="ghost" asChild>
            <Link
              href={accessHref(accessPath, table.model, id)}
              title="Who may do what with it"
              aria-label="Access to the record"
            >
              <ShieldQuestion />
            </Link>
          </Button>
        ) : null}
        {remove ? (
          <Button
            size="icon-sm"
            variant="ghost"
            title="Write the SQL that deletes it"
            aria-label="Delete the record"
            onClick={() => onSql(remove)}
          >
            <Trash2 />
          </Button>
        ) : null}
        <Button
          size="icon-sm"
          variant="ghost"
          aria-label="Close the record"
          onClick={onClose}
        >
          <X />
        </Button>
      </div>
      <dl className="grid gap-3">
        {page.columns.map((name, i) => {
          const update = editable && updateSql(table, page, row, name, dialect);
          return (
            // biome-ignore lint/suspicious/noArrayIndexKey: a query may give two columns one name.
            <div key={i} className="group grid gap-0.5">
              <dt className="flex h-6 items-center text-xs text-muted-foreground">
                {name}
                {update ? (
                  <Button
                    size="icon-xs"
                    variant="ghost"
                    title="Write the SQL that changes it"
                    aria-label={`Change ${name}`}
                    className="ml-auto opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
                    onClick={() => onSql(update)}
                  >
                    <Pencil />
                  </Button>
                ) : null}
              </dt>
              <dd className="max-h-60 overflow-y-auto text-sm break-words whitespace-pre-wrap">
                <Value
                  value={row[i]}
                  to={referenceOf(items, table, name)}
                  named={page.names[name]?.[row[i] ?? ""]}
                />
              </dd>
            </div>
          );
        })}
      </dl>
      {id ? (
        <NamedBy catalog={catalog} table={table} id={id} seen={seen} />
      ) : null}
    </aside>
  );
}

function NamedBy({
  catalog,
  table,
  id,
  seen,
}: {
  catalog: Catalog;
  table: DbTable;
  id: string;
  seen: SeenAs | null;
}) {
  const { client, path } = useDatabase();
  const from = incoming(
    // The other tables look empty to anyone else.
    seen ? catalog.items.filter((t) => t.app) : catalog.items,
    table,
  );
  const sql = incomingSql(catalog.items, from, id, catalog.dialect);
  const { data } = useQuery({
    queryKey: ["database-incoming", client.id, sql, asCaller(seen)],
    queryFn: ({ signal }) =>
      client.request<Page>("/query", {
        body: { sql, limit: 1000, ...asCaller(seen) },
        signal,
      }),
    enabled: sql !== "",
    retry: false,
    refetchOnWindowFocus: false,
  });
  const places = (data?.rows ?? []).filter((r) => Number(r[1]) > 0);
  if (places.length === 0) return null;

  return (
    <section className="grid gap-1 border-t pt-4">
      <h3 className="text-xs font-medium text-muted-foreground uppercase">
        Named by
      </h3>
      {places.map(([place, records]) => {
        const { table: name, column } = from[Number(place)];
        return (
          <Link
            key={place}
            href={tableHref(path, name, { column, value: id })}
            className="flex items-baseline gap-2 rounded-md px-2 py-1.5 text-sm hover:bg-muted"
          >
            <span className="text-link">{name}</span>
            <span className="truncate text-xs text-muted-foreground">
              {column}
            </span>
            <span className="ml-auto text-xs tabular-nums">
              {Number(records).toLocaleString("en")}
            </span>
          </Link>
        );
      })}
    </section>
  );
}

"use client";

import { ArrowDown, ArrowUp, ChevronsUpDown } from "lucide-react";
import { Value } from "@/components/database/value";
import {
  type DbTable,
  type Page,
  type Row,
  referenceOf,
  shortId,
  type View,
} from "@/lib/database";
import { cn } from "@/lib/utils";

const NUMERIC = /^(small|big)?int|^integer|^numeric|^real|^double|^decimal/;

export function ResultGrid({
  page,
  tables,
  table,
  sort,
  onSort,
  selected,
  onSelect,
}: {
  page: Page;
  tables: DbTable[];
  table: DbTable;
  sort?: View["sort"];
  /** None for a query of one's own, which has its own order. */
  onSort?: (column: string) => void;
  selected: Row | null;
  onSelect: (row: Row) => void;
}) {
  const columns = page.columns.map((name) => {
    const known = table.columns.find((c) => c.name === name);
    return {
      name,
      known,
      to: referenceOf(tables, table, name),
      numeric: known ? NUMERIC.test(known.type) && !known.references : false,
    };
  });

  return (
    <table className="w-max min-w-full border-separate border-spacing-0 text-left text-sm whitespace-nowrap">
      <thead>
        <tr>
          {columns.map(({ name, known, to, numeric }, i) => {
            const by = sort?.column === name ? sort : undefined;
            const Icon = by ? (by.desc ? ArrowDown : ArrowUp) : ChevronsUpDown;
            const facts = [
              known?.type,
              known?.primary ? "PK" : to ? "FK" : undefined,
            ].filter(Boolean);
            return (
              <th
                // biome-ignore lint/suspicious/noArrayIndexKey: a query may give two columns one name.
                key={i}
                scope="col"
                aria-sort={
                  by ? (by.desc ? "descending" : "ascending") : undefined
                }
                className="sticky top-0 z-10 border-r border-b bg-muted p-0 font-medium"
              >
                <button
                  type="button"
                  disabled={!onSort || !known}
                  onClick={() => onSort?.(name)}
                  className={cn(
                    "flex w-full items-center gap-3 px-3 py-1.5 enabled:hover:bg-accent",
                    numeric && "text-right",
                  )}
                >
                  <span className="grow text-inherit">
                    <span className="block text-left in-[.text-right]:text-right">
                      {name}
                    </span>
                    <span className="block text-left font-mono text-[0.7rem] font-normal text-muted-foreground in-[.text-right]:text-right">
                      {facts.join(" · ") || "\u00a0"}
                    </span>
                  </span>
                  {onSort && known ? (
                    <Icon
                      className={cn(
                        "size-3.5 shrink-0",
                        by
                          ? "text-primary dark:text-chart-2"
                          : "text-muted-foreground/60",
                      )}
                    />
                  ) : null}
                </button>
              </th>
            );
          })}
        </tr>
      </thead>
      <tbody>
        {page.rows.map((row, r) => (
          <tr
            // biome-ignore lint/suspicious/noArrayIndexKey: rows of any query have no key.
            key={r}
            aria-selected={row === selected}
            onClick={() => onSelect(row)}
            className="cursor-pointer hover:bg-muted/60 aria-selected:bg-primary/10 dark:aria-selected:bg-primary/25"
          >
            {columns.map(({ name, known, to, numeric }, i) => (
              <td
                // biome-ignore lint/suspicious/noArrayIndexKey: as its column.
                key={i}
                className={cn(
                  "max-w-80 truncate border-r border-b px-3 py-2",
                  numeric && "text-right tabular-nums",
                )}
              >
                {known?.primary && row[i] !== null ? (
                  <button
                    type="button"
                    title={row[i] ?? undefined}
                    className="font-mono text-xs"
                    onClick={() => onSelect(row)}
                  >
                    {shortId(row[i] ?? "")}
                  </button>
                ) : (
                  <Value
                    value={row[i]}
                    to={to}
                    named={page.names[name]?.[row[i] ?? ""]}
                  />
                )}
              </td>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  );
}

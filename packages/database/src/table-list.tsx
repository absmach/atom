"use client";

import { cn } from "@atom/ui/cn";
import { Input } from "@atom/ui/input";
import { Link } from "@atom/ui/navigation";
import { Pane } from "@atom/ui/pane";
import { ChevronRight, Search, Table2 } from "lucide-react";
import * as React from "react";
import { tableHref, useDatabase } from "./client";
import type { DbTable } from "./sql";

export function rowCount(table: DbTable) {
  if (table.rows === null) return "";
  return `${table.estimated ? "~" : ""}${table.rows.toLocaleString("en")}`;
}

/** The app's tables first; the others, Atom's own among them, folded away
 * until looked for. */
export function TableList({
  tables,
  current,
  children,
}: {
  tables: DbTable[];
  current: DbTable | null;
  children?: React.ReactNode;
}) {
  const [find, setFind] = React.useState("");
  const [open, setOpen] = React.useState(current?.app === false);
  const wanted = find.trim().toLowerCase();
  const found = tables.filter((t) => t.name.toLowerCase().includes(wanted));
  const own = found.filter((t) => t.app);
  const other = found.filter((t) => !t.app);
  const unfolded = open || wanted !== "";

  return (
    <Pane
      name="tables"
      label="Tables and pages"
      side="left"
      width={240}
      least={180}
      most={600}
      className="hidden md:flex"
    >
      <div className="flex min-h-0 grow flex-col gap-3 overflow-y-auto p-3">
        <div className="relative">
          <Search className="absolute top-2.5 left-2.5 size-4 text-muted-foreground" />
          <Input
            aria-label="Find a table"
            placeholder="Find a table"
            className="pl-8"
            value={find}
            onChange={(e) => setFind(e.target.value)}
          />
        </div>
        <nav aria-label="Tables" className="grid gap-3">
          <div>
            <Heading>Tables · {own.length}</Heading>
            <Links tables={own} current={current} />
          </div>
          {other.length > 0 ? (
            <div className="border-t pt-3">
              <button
                type="button"
                aria-expanded={unfolded}
                onClick={() => setOpen(!unfolded)}
                className="flex w-full items-center gap-1 text-left"
              >
                <ChevronRight
                  className={cn(
                    "size-3 text-muted-foreground transition-transform",
                    unfolded && "rotate-90",
                  )}
                />
                <Heading>Other · {other.length}</Heading>
              </button>
              {unfolded ? <Links tables={other} current={current} /> : null}
            </div>
          ) : null}
          {found.length === 0 ? (
            <p className="px-2 text-sm text-muted-foreground">No such table.</p>
          ) : null}
        </nav>
        {children}
      </div>
    </Pane>
  );
}

function Heading({ children }: { children: React.ReactNode }) {
  return (
    <span className="px-2 py-1 text-xs font-medium text-muted-foreground uppercase">
      {children}
    </span>
  );
}

function Links({
  tables,
  current,
}: {
  tables: DbTable[];
  current: DbTable | null;
}) {
  const { path } = useDatabase();
  return (
    <ul className="mt-1 grid gap-0.5">
      {tables.map((t) => (
        <li key={t.name}>
          <Link
            href={tableHref(path, t.name)}
            aria-current={t === current ? "page" : undefined}
            className="flex items-center gap-2 rounded-md px-2 py-1.5 text-sm hover:bg-muted aria-[current=page]:bg-tint aria-[current=page]:font-medium aria-[current=page]:text-link"
          >
            <Table2 className="size-3.5 shrink-0 text-muted-foreground" />
            <span className="truncate" title={t.name}>
              {t.name}
            </span>
            <span className="ml-auto text-xs text-muted-foreground tabular-nums">
              {rowCount(t)}
            </span>
          </Link>
        </li>
      ))}
    </ul>
  );
}

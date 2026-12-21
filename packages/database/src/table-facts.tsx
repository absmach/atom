import { Badge } from "@atom/ui/badge";
import { Link } from "@atom/ui/navigation";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@atom/ui/table";
import { tableHref, useDatabase } from "./client";
import type { DbTable } from "./sql";

export function ColumnList({ table }: { table: DbTable }) {
  const { path } = useDatabase();
  return (
    <div className="grid gap-6">
      <div className="rounded-md border bg-card">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Column</TableHead>
              <TableHead>Type</TableHead>
              <TableHead>Default</TableHead>
              <TableHead>Key</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {table.columns.map((c) => (
              <TableRow key={c.name}>
                <TableCell className="font-medium">{c.name}</TableCell>
                <TableCell className="font-mono text-xs">
                  {c.type}
                  {c.nullable ? (
                    <span className="text-muted-foreground"> or null</span>
                  ) : null}
                </TableCell>
                <TableCell className="font-mono text-xs text-muted-foreground">
                  {c.default}
                </TableCell>
                <TableCell>
                  <span className="flex items-center gap-2">
                    {c.primary ? (
                      <Badge variant="secondary">Primary</Badge>
                    ) : null}
                    {c.references ? (
                      <Link
                        href={tableHref(path, c.references)}
                        className="text-link hover:underline"
                      >
                        → {c.references}
                      </Link>
                    ) : null}
                  </span>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </div>
      {table.checks.length > 0 ? (
        <section className="grid gap-2">
          <h2 className="font-semibold">Checks</h2>
          <Definitions items={table.checks} />
        </section>
      ) : null}
    </div>
  );
}

export function IndexList({ table }: { table: DbTable }) {
  if (table.indexes.length === 0)
    return <p className="text-sm text-muted-foreground">No indexes.</p>;
  return (
    <ul className="divide-y rounded-md border bg-card">
      {table.indexes.map((ix) => (
        <li key={ix.name} className="grid gap-1 p-3">
          <span className="flex items-center gap-2 text-sm font-medium">
            {ix.name}
            {ix.unique ? <Badge variant="secondary">Unique</Badge> : null}
          </span>
          <code className="text-xs break-words text-muted-foreground">
            {ix.definition}
          </code>
        </li>
      ))}
    </ul>
  );
}

function Definitions({ items }: { items: string[] }) {
  return (
    <ul className="divide-y rounded-md border bg-card">
      {items.map((text) => (
        <li key={text} className="p-3">
          <code className="text-xs break-words">{text}</code>
        </li>
      ))}
    </ul>
  );
}

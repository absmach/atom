"use client";

import { CallerPicker } from "@atom/database/caller-picker";
import { tableHref, useDatabase } from "@atom/database/client";
import {
  type Catalog,
  type DbTable,
  type Page,
  type Row,
  recordsSql,
  type SeenAs,
  shortId,
} from "@atom/database/sql";
import { AsyncCombobox, type ComboOption } from "@atom/ui/async-combobox";
import { cn } from "@atom/ui/cn";
import { Label } from "@atom/ui/label";
import { Link, useNavigation } from "@atom/ui/navigation";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@atom/ui/table";
import { useQuery } from "@tanstack/react-query";
import { Check, Minus, X } from "lucide-react";
import * as React from "react";
import { type Access, type Answer, deciding } from "./access";

const RECORDS = 20;

export type Asked = { seen: SeenAs; model: string; id: string };

/** What someone may do with a record, and which rule says so: asked of the
 * rules themselves, on the database as it is. */
export function AccessPage({
  tools,
}: {
  /** What else to do with an answer. */
  tools?: (asked: Asked, access: Access) => React.ReactNode;
}) {
  const { client, accessPath = "" } = useDatabase();
  const { search, navigate } = useNavigation();
  const [seen, setSeen] = React.useState<SeenAs | null>(null);
  const { data: catalog, error } = useQuery({
    queryKey: ["database", client.id],
    queryFn: ({ signal }) => client.request<Catalog>("", { signal }),
    retry: false,
    staleTime: 60_000,
  });
  const tables = (catalog?.items ?? []).filter((t) => t.app && t.model);
  const wanted = search.get("model");
  const table = tables.find((t) => t.model === wanted) ?? tables[0];
  const id = search.get("id") ?? "";
  const model = table?.model;

  function ask(next: { model?: string; id?: string }) {
    const params = new URLSearchParams({ model: next.model ?? model ?? "" });
    if (next.id) params.set("id", next.id);
    navigate(`${accessPath}?${params}`, { replace: true, scroll: false });
  }

  if (error)
    return (
      <p role="alert" className="text-sm text-destructive">
        {error.message}
      </p>
    );
  if (!catalog) return null;
  if (!table || !model)
    return (
      <p className="text-sm text-muted-foreground">
        The app has no models to ask about.
      </p>
    );
  return (
    <div className="grid items-start gap-6 lg:grid-cols-[20rem_minmax(0,1fr)]">
      <div className="grid grid-cols-1 gap-4 rounded-lg border bg-card p-4">
        <CallerPicker catalog={catalog} onChange={setSeen} />
        <div className="grid grid-cols-1 gap-1.5">
          <Label htmlFor="access-model">Model</Label>
          <Select value={model} onValueChange={(model) => ask({ model })}>
            <SelectTrigger id="access-model" className="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {tables.map((t) => (
                <SelectItem key={t.name} value={t.model ?? ""}>
                  {t.model}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <div className="grid grid-cols-1 gap-1.5">
          <Label htmlFor="access-record">Record</Label>
          <RecordPicker
            key={table.name}
            table={table}
            dialect={catalog.dialect}
            id={id}
            onChange={(id) => ask({ id })}
          />
        </div>
      </div>
      {seen && id ? (
        <Answers asked={{ seen, model, id }} table={table} tools={tools} />
      ) : (
        <p className="p-4 text-sm text-muted-foreground">
          Choose who asks and a record, to see what the rules let them do with
          it, and why.
        </p>
      )}
    </div>
  );
}

function RecordPicker({
  table,
  dialect,
  id,
  onChange,
}: {
  table: DbTable;
  dialect: Catalog["dialect"];
  id: string;
  onChange: (id: string) => void;
}) {
  const { client } = useDatabase();
  const option = ([id, name]: Row): ComboOption => ({
    value: id ?? "",
    label: name && name !== id ? name : shortId(id ?? ""),
  });
  const read = async (sql: string | null, offset: number, s?: AbortSignal) =>
    sql
      ? client.request<Page>("/query", {
          body: { sql, limit: RECORDS, offset },
          signal: s,
        })
      : null;
  return (
    <AsyncCombobox
      id="access-record"
      value={id}
      onChange={onChange}
      queryKey={["database-query", client.id, "records", table.name]}
      placeholder="Any record"
      searchPlaceholder="Find by name or id"
      fetchPage={async ({ search, offset, signal }) => {
        const sql = recordsSql(table, search.trim(), dialect);
        const page = await read(sql, offset, signal);
        return {
          items: page?.rows.map(option) ?? [],
          nextOffset: page?.more ? offset + RECORDS : null,
        };
      }}
      fetchSelected={async ({ value, signal }) => {
        const sql = recordsSql(table, "", dialect, value);
        const page = await read(sql, 0, signal);
        return page?.rows[0] ? option(page.rows[0]) : null;
      }}
    />
  );
}

function Answers({
  asked,
  table,
  tools,
}: {
  asked: Asked;
  table: DbTable;
  tools?: (asked: Asked, access: Access) => React.ReactNode;
}) {
  const { client, path } = useDatabase();
  const { seen, model, id } = asked;
  const body = {
    caller: seen.caller.id,
    tenant: seen.tenant?.id ?? null,
    model,
    id,
  };
  const { data, error } = useQuery({
    // Beside the explorer's own answers, as the same changes make it old.
    queryKey: ["database-query", client.id, "access", body],
    queryFn: ({ signal }) =>
      client.request<Access>("/access", { body, signal }),
    retry: false,
  });
  if (error)
    return (
      <p role="alert" className="p-4 text-sm text-destructive">
        {error.message}
      </p>
    );
  if (!data) return null;
  if (!data.found)
    return (
      <p className="p-4 text-sm">There is no such {model}. It may be gone.</p>
    );
  return (
    <div className="grid min-w-0 gap-6">
      <section className="grid gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="grow font-semibold">
            {seen.caller.name}{" "}
            <span className="font-normal text-muted-foreground">
              {seen.tenant ? `in ${seen.tenant.name}` : "outside any tenant"}
            </span>
          </h2>
          <Link
            href={tableHref(path, table.name, { column: "id", value: id })}
            className="text-sm text-link hover:underline"
          >
            Show the record
          </Link>
          {tools?.(asked, data)}
        </div>
        <ul className="divide-y rounded-lg border bg-card">
          {data.actions.map((a) => (
            <ActionAnswer key={a.action} answer={a} />
          ))}
        </ul>
        <p className="text-xs text-muted-foreground">
          Creating is not here: that is asked of the new record as it is sent.
        </p>
      </section>
      <section className="grid gap-2">
        <h2 className="font-semibold">Fields</h2>
        <div className="rounded-lg border bg-card">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>Field</TableHead>
                <TableHead>May read</TableHead>
                <TableHead>May change</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {data.fields.map((f) => (
                <TableRow key={f.name}>
                  <TableCell>
                    <code>{f.name}</code>
                    {f.ruled ? (
                      <span className="ml-2 text-xs text-muted-foreground">
                        has rules of its own
                      </span>
                    ) : null}
                  </TableCell>
                  <TableCell>
                    <Mark yes={f.read} />
                  </TableCell>
                  <TableCell>
                    <Mark yes={f.update} />
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </div>
      </section>
    </div>
  );
}

function Mark({ yes }: { yes: boolean }) {
  const Icon = yes ? Check : X;
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1 text-sm font-medium",
        yes ? "text-emerald-700 dark:text-emerald-400" : "text-destructive",
      )}
    >
      <Icon aria-hidden="true" className="size-4" /> {yes ? "Yes" : "No"}
    </span>
  );
}

const KINDS = { guard: "First", allow: "Allows", deny: "Forbids" };

function ActionAnswer({ answer }: { answer: Answer }) {
  const why = deciding(answer);
  return (
    <li>
      <details className="group">
        <summary className="flex cursor-pointer flex-wrap items-baseline gap-x-4 gap-y-1 px-4 py-3">
          <span className="w-32 font-medium">{answer.action}</span>
          <Mark yes={answer.allowed} />
          <span className="min-w-0 grow basis-64 text-sm text-muted-foreground">
            {why}
          </span>
        </summary>
        <ul className="grid gap-1.5 border-t bg-muted/40 px-4 py-3 text-sm">
          {answer.steps.map((s, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: the order is theirs
            <li key={i} className="flex items-baseline gap-3">
              <span className="w-16 shrink-0 text-xs text-muted-foreground">
                {KINDS[s.kind]}
              </span>
              {s.holds ? (
                <Check
                  aria-label="Holds"
                  className="size-3.5 shrink-0 translate-y-0.5"
                />
              ) : (
                <Minus
                  aria-label="Does not hold"
                  className="size-3.5 shrink-0 translate-y-0.5 text-muted-foreground"
                />
              )}
              <code
                className={cn(
                  "min-w-0 text-xs break-words",
                  !s.holds && "text-muted-foreground",
                )}
              >
                {s.rule}
              </code>
            </li>
          ))}
        </ul>
      </details>
    </li>
  );
}

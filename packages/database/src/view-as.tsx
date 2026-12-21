"use client";

import { AsyncCombobox, type ComboOption } from "@atom/ui/async-combobox";
import { Button } from "@atom/ui/button";
import { Label } from "@atom/ui/label";
import { Popover, PopoverContent, PopoverTrigger } from "@atom/ui/popover";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { useQuery } from "@tanstack/react-query";
import { Eye, X } from "lucide-react";
import * as React from "react";
import { useDatabase } from "./client";
import {
  asCaller,
  type Catalog,
  callerSql,
  callersSql,
  type DbTable,
  ident,
  type Page,
  type Row,
  type SeenAs,
  tenantsSql,
} from "./sql";

const OUTSIDE = "outside";
const CALLERS = 20;
/** Picks a caller, and which of their tenants they work in. */
export function CallerPicker({
  catalog,
  onChange,
  initial,
}: {
  catalog: Catalog;
  /** Nobody until there is a caller and their tenants are known. */
  onChange: (seen: SeenAs | null) => void;
  initial?: { caller: string; tenant: string | null };
}) {
  const { dialect, items } = catalog;
  const { client, tenant: current } = useDatabase();
  const [caller, setCaller] = React.useState<ComboOption | null>(null);
  const [callerId, setCallerId] = React.useState(initial?.caller ?? "");
  const [picked, setPicked] = React.useState<string | null>(
    initial ? (initial.tenant ?? OUTSIDE) : null,
  );
  const id = React.useId();

  async function callers(at: {
    search: string;
    offset: number;
    signal?: AbortSignal;
  }) {
    const sql = callersSql(items, at.search.trim(), dialect);
    if (!sql) return { items: [], nextOffset: null };
    const page = await client.request<Page>("/query", {
      body: { sql, limit: CALLERS, offset: at.offset },
      signal: at.signal,
    });
    return {
      items: page.rows.map(callerOption),
      nextOffset: page.more ? at.offset + CALLERS : null,
    };
  }
  async function named(at: { value: string; signal?: AbortSignal }) {
    const sql = callerSql(items, at.value, dialect);
    if (!sql) return null;
    const page = await client.request<Page>("/query", {
      body: { sql, limit: 1 },
      signal: at.signal,
    });
    return page.rows[0] ? callerOption(page.rows[0]) : null;
  }

  const { data, error, isFetching } = useQuery({
    queryKey: ["database-tenants", client.id, callerId],
    enabled: callerId !== "",
    queryFn: ({ signal }) =>
      client.request<Page>("/query", {
        body: { sql: tenantsSql(items, callerId, dialect), limit: 1000 },
        signal,
      }),
    retry: false,
  });
  const tenants = React.useMemo(() => {
    const own = (data?.rows ?? []).map(([id, name]) => ({
      id: id ?? "",
      name: name ?? id ?? "",
    }));
    // Who runs the platform may work in a tenant without being its member.
    const more = data && current && !own.some((t) => t.id === current.id);
    return more ? [...own, current] : own;
  }, [data, current]);
  const suggested =
    tenants.find((t) => t.id === current?.id)?.id ?? tenants[0]?.id ?? OUTSIDE;
  const tenant = picked ?? suggested;

  const change = React.useEffectEvent(onChange);
  // biome-ignore lint/correctness/useExhaustiveDependencies: an effect event is not a dependency.
  React.useEffect(() => {
    change(
      data && caller?.value === callerId
        ? {
            caller: { id: caller.value, name: caller.label },
            tenant: tenants.find((t) => t.id === tenant) ?? null,
          }
        : null,
    );
  }, [data, caller, callerId, tenants, tenant]);

  return (
    <>
      <div className="grid grid-cols-1 gap-1.5">
        <Label htmlFor={`${id}-who`}>Who</Label>
        <AsyncCombobox
          id={`${id}-who`}
          value={callerId}
          onChange={(id) => {
            setCallerId(id);
            setPicked(null);
          }}
          onSelectedChange={setCaller}
          queryKey={["database-callers", client.id]}
          fetchPage={callers}
          fetchSelected={named}
          placeholder="A person, device or service"
          searchPlaceholder="Find by name"
        />
      </div>
      <div className="grid grid-cols-1 gap-1.5">
        <Label htmlFor={`${id}-in`}>Working in</Label>
        <Select
          value={data ? tenant : ""}
          onValueChange={setPicked}
          disabled={!data}
        >
          <SelectTrigger id={`${id}-in`} className="w-full">
            <SelectValue placeholder={isFetching ? "Loading…" : "A tenant"} />
          </SelectTrigger>
          <SelectContent>
            {tenants.map((t) => (
              <SelectItem key={t.id} value={t.id}>
                {t.name}
              </SelectItem>
            ))}
            <SelectItem value={OUTSIDE}>Outside any tenant</SelectItem>
          </SelectContent>
        </Select>
        {error ? (
          <p role="alert" className="text-sm text-destructive">
            {error.message}
          </p>
        ) : null}
      </div>
    </>
  );
}

function callerOption([id, name, kind]: Row): ComboOption {
  return {
    value: id ?? "",
    label: name ?? id ?? "",
    detail: kind?.replaceAll("_", " "),
  };
}

/** Picks whom to see the database as. */
export function ViewAs({
  catalog,
  onView,
}: {
  catalog: Catalog;
  onView: (seen: SeenAs) => void;
}) {
  const [open, setOpen] = React.useState(false);
  const [seen, setSeen] = React.useState<SeenAs | null>(null);
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button size="sm" variant="outline">
          <Eye /> View as
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-80 gap-4">
        <p className="text-sm text-muted-foreground">
          See only what the app's rules let someone read.
        </p>
        <CallerPicker catalog={catalog} onChange={setSeen} />
        <Button
          disabled={!seen}
          onClick={() => {
            if (!seen) return;
            setOpen(false);
            onView(seen);
          }}
        >
          {seen ? `View as ${seen.caller.name}` : "View"}
        </Button>
      </PopoverContent>
    </Popover>
  );
}

/** Says whose eyes these are, and how much of the table they see. */
export function SeenAsBar({
  seen,
  table,
  onStop,
}: {
  seen: SeenAs;
  table: DbTable;
  onStop: () => void;
}) {
  const { client } = useDatabase();
  const sql = `SELECT count(*) FROM ${ident(table.name)}`;
  const { data } = useQuery({
    queryKey: ["database-seen", client.id, sql, asCaller(seen)],
    queryFn: ({ signal }) =>
      client.request<Page>("/query", {
        body: { sql, ...asCaller(seen) },
        signal,
      }),
    retry: false,
    refetchOnWindowFocus: false,
  });
  const count = data?.rows[0]?.[0];
  const all = table.rows?.toLocaleString("en");
  return (
    <output className="flex flex-wrap items-center gap-x-2 gap-y-1 border-b bg-tint px-4 py-1.5 text-sm">
      <Eye aria-hidden="true" className="size-4 shrink-0 text-link" />
      <span>
        Viewing as <strong className="font-semibold">{seen.caller.name}</strong>{" "}
        {seen.tenant ? `in ${seen.tenant.name}` : "outside any tenant"}
      </span>
      {count && !table.app ? (
        <span className="text-muted-foreground">
          No rule of the app is about {table.name}, so it looks empty
        </span>
      ) : count ? (
        <span className="text-muted-foreground">
          Sees {Number(count).toLocaleString("en")}
          {all ? ` of ${table.estimated ? "about " : ""}${all}` : ""} rows
        </span>
      ) : null}
      <Button size="xs" variant="ghost" className="ml-auto" onClick={onStop}>
        <X /> Stop
      </Button>
    </output>
  );
}

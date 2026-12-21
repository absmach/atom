"use client";

import { useQuery } from "@tanstack/react-query";
import { Eye, X } from "lucide-react";
import * as React from "react";
import { useTenant } from "@/components/app-shell/tenant-provider";
import {
  AsyncCombobox,
  type ComboOption,
} from "@/components/ui/async-combobox";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  asCaller,
  type Catalog,
  callersSql,
  type DbTable,
  databaseRequest,
  ident,
  type Page,
  type SeenAs,
  tenantsSql,
} from "@/lib/database";
import { GLOBAL_TENANT } from "@/lib/tenant/context";

const OUTSIDE = "outside";
const CALLERS = 20;
/** Picks whom to see the database as, and in which of their tenants. */
export function ViewAs({
  catalog,
  onView,
}: {
  catalog: Catalog;
  onView: (seen: SeenAs) => void;
}) {
  const { dialect, items } = catalog;
  const { selection } = useTenant();
  const [open, setOpen] = React.useState(false);
  const [caller, setCaller] = React.useState<ComboOption | null>(null);
  const [callerId, setCallerId] = React.useState("");
  const [picked, setPicked] = React.useState<string | null>(null);

  async function callers(at: {
    search: string;
    offset: number;
    signal?: AbortSignal;
  }) {
    const sql = callersSql(items, at.search.trim(), dialect);
    if (!sql) return { items: [], nextOffset: null };
    const page = await databaseRequest<Page>("/query", {
      body: { sql, limit: CALLERS, offset: at.offset },
      signal: at.signal,
    });
    return {
      items: page.rows.map(([id, name, kind]) => ({
        value: id ?? "",
        label: name ?? id ?? "",
        detail: kind?.replaceAll("_", " "),
      })),
      nextOffset: page.more ? at.offset + CALLERS : null,
    };
  }

  const { data, error, isFetching } = useQuery({
    queryKey: ["database-tenants", callerId],
    enabled: callerId !== "",
    queryFn: ({ signal }) =>
      databaseRequest<Page>("/query", {
        body: { sql: tenantsSql(items, callerId, dialect), limit: 1000 },
        signal,
      }),
    retry: false,
  });
  const tenants = (data?.rows ?? []).map(([id, name]) => ({
    id: id ?? "",
    name: name ?? id ?? "",
  }));
  // Who runs the platform may work in a tenant without being its member.
  if (
    data &&
    selection.id !== GLOBAL_TENANT &&
    !tenants.some((t) => t.id === selection.id)
  ) {
    tenants.push({ id: selection.id, name: selection.name });
  }
  const suggested =
    tenants.find((t) => t.id === selection.id)?.id ?? tenants[0]?.id ?? OUTSIDE;
  const tenant = picked ?? suggested;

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
        <div className="grid gap-1.5">
          <Label htmlFor="view-as-caller">Who</Label>
          <AsyncCombobox
            id="view-as-caller"
            value={callerId}
            onChange={(id) => {
              setCallerId(id);
              setPicked(null);
            }}
            onSelectedChange={setCaller}
            queryKey={["database-callers"]}
            fetchPage={callers}
            placeholder="A person, device or service"
            searchPlaceholder="Find by name"
          />
        </div>
        <div className="grid gap-1.5">
          <Label htmlFor="view-as-tenant">Working in</Label>
          <Select
            value={data ? tenant : ""}
            onValueChange={setPicked}
            disabled={!data}
          >
            <SelectTrigger id="view-as-tenant" className="w-full">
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
        <Button
          disabled={!data || !caller}
          onClick={() => {
            if (!caller) return;
            setOpen(false);
            onView({
              caller: { id: caller.value, name: caller.label },
              tenant: tenants.find((t) => t.id === tenant) ?? null,
            });
          }}
        >
          {caller ? `View as ${caller.label}` : "View"}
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
  const sql = `SELECT count(*) FROM ${ident(table.name)}`;
  const { data } = useQuery({
    queryKey: ["database-seen", sql, asCaller(seen)],
    queryFn: ({ signal }) =>
      databaseRequest<Page>("/query", {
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

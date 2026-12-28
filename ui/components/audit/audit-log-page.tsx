"use client";

import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import {
  DataTableRows,
  DataTableViewOptions,
  PAGE_SIZES,
} from "@atom/ui/data-table";
import { DateTimePicker } from "@atom/ui/date-time-picker";
import { Input } from "@atom/ui/input";
import { JsonEditor } from "@atom/ui/json-editor";
import { Label } from "@atom/ui/label";
import { useNavigation } from "@atom/ui/navigation";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { Sheet, SheetContent, SheetHeader, SheetTitle } from "@atom/ui/sheet";
import { Skeleton } from "@atom/ui/skeleton";
import { useQuery } from "@tanstack/react-query";
import {
  type ColumnDef,
  getCoreRowModel,
  useReactTable,
  type VisibilityState,
} from "@tanstack/react-table";
import { Clock, Search } from "lucide-react";
import * as React from "react";
import { useTenant } from "@/components/app-shell/tenant-provider";
import { AuditExportDialog } from "@/components/audit/audit-export-dialog";
import {
  AUDIT_LOGS_QUERY,
  type AuditLogItem,
} from "@/components/audit/audit-logs";
import { CopyableId } from "@/components/copyable-id";
import { StatusBadge } from "@/components/crud/status-badge";
import { DisplayTimeCell } from "@/components/display-time";
import { LoadProblem } from "@/components/load-problem";
import { graphqlClient } from "@/lib/graphql/client";
import { useNameMap } from "@/lib/reconcile/use-name-map";
import { tenantQueryValue } from "@/lib/tenant/context";

const AUDIT_INSPECT_ENTITY_QUERY = `query AuditInspectEntity($id: ID!) { entity(id: $id) { id name kind } }`;
const AUDIT_INSPECT_TENANT_QUERY = `query AuditInspectTenant($id: ID!) { tenant(id: $id) { id name } }`;

// ─── GraphQL ──────────────────────────────────────────────────────────────────

const AUDIT_RETENTION_QUERY = `
  query AuditRetentionStatus {
    systemStatus {
      auditRetention {
        enabled
        days
        cleanupIntervalSecs
        cleanupBatchSize
        lastCleanup
      }
    }
  }
`;

// ─── Types / constants ────────────────────────────────────────────────────────

const DEFAULT_PAGE_SIZE = 20;
const NONE = "__none__";

type AuditLogsResponse = {
  auditLogs: { total: number; items: AuditLogItem[] };
};

type AuditRetentionResponse = {
  systemStatus: {
    auditRetention: {
      enabled: boolean;
      days: number;
      cleanupIntervalSecs: number;
      cleanupBatchSize: number;
      lastCleanup: Record<string, unknown> | null;
    };
  };
};

// ─── URL param hook ───────────────────────────────────────────────────────────

function useAuditParams() {
  const { pathname, search: searchParams, navigate } = useNavigation();

  const page = Math.max(1, Number(searchParams.get("audit.page") ?? "1") || 1);
  const rawLimit = Number(
    searchParams.get("audit.limit") ?? String(DEFAULT_PAGE_SIZE),
  );
  const limit = (PAGE_SIZES as readonly number[]).includes(rawLimit)
    ? rawLimit
    : DEFAULT_PAGE_SIZE;
  const event = searchParams.get("audit.event") ?? "";
  const outcome = searchParams.get("audit.outcome") ?? "";
  const from = searchParams.get("audit.from") ?? "";
  const to = searchParams.get("audit.to") ?? "";

  function buildUrl(updates: Record<string, string | null>) {
    const params = new URLSearchParams(searchParams.toString());
    for (const [key, value] of Object.entries(updates)) {
      if (value === null || value === "") params.delete(key);
      else params.set(key, value);
    }
    const qs = params.toString();
    return `${pathname}${qs ? `?${qs}` : ""}`;
  }

  function setParams(updates: Record<string, string | null>, resetPage = true) {
    const merged = resetPage ? { ...updates, "audit.page": null } : updates;
    navigate(buildUrl(merged));
  }

  function clearFilters() {
    navigate(pathname);
  }

  return {
    page,
    limit,
    event,
    outcome,
    from,
    to,
    buildUrl,
    setParams,
    clearFilters,
  };
}

// ─── Page component ───────────────────────────────────────────────────────────

export function AuditLogPage() {
  const params = useAuditParams();
  const { selection } = useTenant();
  const [inspected, setInspected] = React.useState<AuditLogItem | null>(null);

  const variables = React.useMemo(
    () => ({
      limit: params.limit,
      offset: (params.page - 1) * params.limit,
      event: params.event || undefined,
      outcome: params.outcome || undefined,
      from: params.from || undefined,
      to: params.to || undefined,
      tenantId: tenantQueryValue(selection) ?? undefined,
    }),
    [
      params.page,
      params.limit,
      params.event,
      params.outcome,
      params.from,
      params.to,
      selection,
    ],
  );

  const { data, error, isPlaceholderData, refetch } = useQuery({
    queryKey: ["audit-logs", variables],
    queryFn: ({ signal }) =>
      graphqlClient<AuditLogsResponse>({
        query: AUDIT_LOGS_QUERY,
        variables,
        signal,
      }),
    staleTime: 15_000,
    placeholderData: (prev) => prev,
  });
  const retention = useQuery({
    queryKey: ["audit", "retention-status"],
    queryFn: ({ signal }) =>
      graphqlClient<AuditRetentionResponse>({
        query: AUDIT_RETENTION_QUERY,
        signal,
      }),
    staleTime: 60_000,
  });

  const items = data?.auditLogs.items ?? [];
  const total = data?.auditLogs.total ?? 0;

  const nameMap = useNameMap({
    entityIds: items
      .flatMap((i) => [
        i.actorEntityId,
        i.targetKind === "entity" ? i.targetId : null,
      ])
      .filter((id): id is string => Boolean(id)),
  });

  const columns = React.useMemo<ColumnDef<AuditLogItem>[]>(
    () => [
      {
        accessorKey: "createdAt",
        header: "Time",
        cell: ({ getValue }) => <DisplayTimeCell time={String(getValue())} />,
      },
      {
        accessorKey: "event",
        header: "Event",
        cell: ({ getValue }) => (
          <span className="font-mono text-xs">{String(getValue())}</span>
        ),
      },
      {
        accessorKey: "outcome",
        header: "Outcome",
        cell: ({ getValue }) => <StatusBadge value={getValue()} />,
      },
      {
        accessorKey: "actorEntityId",
        header: "Actor",
        cell: ({ getValue }) => {
          const v = getValue() as string | null;
          if (!v)
            return <span className="text-xs text-muted-foreground">—</span>;
          const name = nameMap.get(v);
          return name ? (
            <span className="text-sm">{name}</span>
          ) : (
            <span className="font-mono text-xs text-muted-foreground">
              {v.slice(0, 8)}…
            </span>
          );
        },
      },
      {
        id: "target",
        header: "Target",
        cell: ({ row }) => {
          const { targetKind, targetId } = row.original;
          if (!targetKind && !targetId) {
            return <span className="text-xs text-muted-foreground">—</span>;
          }
          const label =
            targetKind === "entity" && targetId
              ? (nameMap.get(targetId) ?? `${targetId.slice(0, 8)}…`)
              : targetId
                ? `${targetKind ?? "object"}:${targetId.slice(0, 8)}…`
                : (targetKind ?? "object");
          return <span className="text-sm">{label}</span>;
        },
      },
      {
        accessorKey: "tenantId",
        header: "Tenant",
        cell: ({ getValue }) => {
          const v = getValue() as string | null;
          return v ? (
            <span className="font-mono text-xs text-muted-foreground">
              {v.slice(0, 8)}…
            </span>
          ) : (
            <span className="text-xs text-muted-foreground">—</span>
          );
        },
      },
      {
        id: "actions",
        header: () => <span className="sr-only">Actions</span>,
        cell: ({ row }) => (
          <div className="flex justify-end">
            <Button
              size="sm"
              variant="outline"
              onClick={() => setInspected(row.original)}
            >
              Inspect
            </Button>
          </div>
        ),
      },
    ],
    [nameMap],
  );

  return (
    <>
      {error ? (
        <LoadProblem
          what="Audit logs"
          error={error}
          retry={() => void refetch()}
        />
      ) : null}

      <AuditTable
        busy={isPlaceholderData}
        failed={Boolean(error)}
        columns={columns}
        data={data && items}
        total={total}
        params={params}
        toolbar={
          <AuditExportDialog
            defaultEvent={params.event}
            defaultOutcome={params.outcome}
            defaultFrom={params.from}
            defaultTo={params.to}
          />
        }
      />

      {/* Below the table, which it would push down when it comes. */}
      <AuditRetentionStatus
        error={retention.error}
        status={retention.data?.systemStatus.auditRetention}
      />

      {/* ── Inspect sheet ── */}
      <Sheet
        open={Boolean(inspected)}
        onOpenChange={(o) => !o && setInspected(null)}
      >
        <SheetContent className="w-full overflow-y-auto sm:w-[min(90vw,48rem)]! sm:max-w-lg!">
          <SheetHeader>
            <SheetTitle>Audit log entry</SheetTitle>
          </SheetHeader>
          {inspected ? <AuditInspect item={inspected} /> : null}
        </SheetContent>
      </Sheet>
    </>
  );
}

function AuditRetentionStatus({
  error,
  status,
}: {
  error: Error | null;
  status?: AuditRetentionResponse["systemStatus"]["auditRetention"];
}) {
  if (error) {
    return (
      <Alert>
        <Clock />
        <AlertTitle>Retention status unavailable</AlertTitle>
        <AlertDescription>{error.message}</AlertDescription>
      </Alert>
    );
  }

  if (!status) return null;

  const deletedRows =
    status.lastCleanup?.deleted_rows ?? status.lastCleanup?.deletedRows ?? 0;

  return (
    <Alert>
      <Clock />
      <AlertTitle className="flex items-center gap-2">
        Audit retention
        <Badge variant={status.enabled ? "secondary" : "outline"}>
          {status.enabled ? "enabled" : "disabled"}
        </Badge>
      </AlertTitle>
      <AlertDescription>
        {status.days} days · batch {status.cleanupBatchSize} · last cleanup
        deleted {String(deletedRows)} rows
      </AlertDescription>
    </Alert>
  );
}

// ─── AuditTable ───────────────────────────────────────────────────────────────

type AuditTableParams = ReturnType<typeof useAuditParams>;

const NO_ROWS: AuditLogItem[] = [];

function AuditTable({
  busy,
  failed,
  columns,
  data,
  total,
  params,
  toolbar,
}: {
  busy: boolean;
  failed: boolean;
  columns: ColumnDef<AuditLogItem>[];
  /** Not there until the first answer. */
  data?: AuditLogItem[];
  total: number;
  params: AuditTableParams;
  toolbar?: React.ReactNode;
}) {
  const {
    page,
    limit,
    event,
    outcome,
    from,
    to,
    buildUrl,
    setParams,
    clearFilters,
  } = params;

  const [columnVisibility, setColumnVisibility] =
    React.useState<VisibilityState>({});

  // Debounced event search
  const searchTimeout = React.useRef<ReturnType<typeof setTimeout>>(null);
  const [searchValue, setSearchValue] = React.useState(event);
  React.useEffect(() => {
    setSearchValue(event);
  }, [event]);

  function handleSearchChange(value: string) {
    setSearchValue(value);
    if (searchTimeout.current) clearTimeout(searchTimeout.current);
    searchTimeout.current = setTimeout(() => {
      setParams({ "audit.event": value || null });
    }, 400);
  }

  const table = useReactTable({
    data: data ?? NO_ROWS,
    columns,
    rowCount: total,
    manualPagination: true,
    getCoreRowModel: getCoreRowModel(),
    onColumnVisibilityChange: setColumnVisibility,
    state: {
      columnVisibility,
      pagination: { pageIndex: page - 1, pageSize: limit },
    },
  });

  const pageCount = total > 0 ? Math.ceil(total / limit) : 1;
  const hasFilters = Boolean(event || outcome || from || to);

  return (
    <div className="grid gap-4">
      {/* Toolbar row */}
      <div className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
        <div className="flex min-w-0 flex-col gap-2 sm:flex-row sm:flex-wrap sm:items-end">
          {/* Event search */}
          <div className="grid gap-1">
            <Label className="text-xs text-muted-foreground">Event</Label>
            <div className="relative">
              <Search className="pointer-events-none absolute left-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
              <Input
                className="w-full pl-9 sm:w-56"
                placeholder="Filter by event…"
                value={searchValue}
                onChange={(e) => handleSearchChange(e.target.value)}
              />
            </div>
          </div>

          {/* Outcome filter */}
          <div className="grid gap-1">
            <Label className="text-xs text-muted-foreground">Outcome</Label>
            <Select
              value={outcome || NONE}
              onValueChange={(v) =>
                setParams({ "audit.outcome": v === NONE ? null : v })
              }
            >
              <SelectTrigger className="w-full sm:w-36">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={NONE}>All outcomes</SelectItem>
                <SelectItem value="allow">Allow</SelectItem>
                <SelectItem value="deny">Deny</SelectItem>
                <SelectItem value="error">Error</SelectItem>
              </SelectContent>
            </Select>
          </div>

          {/* Date range */}
          <div className="grid gap-1">
            <Label className="text-xs text-muted-foreground">From</Label>
            <DateTimePicker
              value={from || undefined}
              onChange={(v) => setParams({ "audit.from": v || null })}
              placeholder="From"
              className="w-52"
            />
          </div>
          <div className="grid gap-1">
            <Label className="text-xs text-muted-foreground">To</Label>
            <DateTimePicker
              value={to || undefined}
              onChange={(v) => setParams({ "audit.to": v || null })}
              placeholder="To"
              className="w-52"
            />
          </div>

          {hasFilters ? (
            <Button
              variant="ghost"
              size="sm"
              className="self-end text-xs"
              onClick={clearFilters}
            >
              Clear
            </Button>
          ) : null}
        </div>

        {/* Right side: view + toolbar */}
        <div className="flex items-center gap-2 self-end">
          <DataTableViewOptions table={table} />
          {toolbar}
        </div>
      </div>

      {data ? (
        <DataTableRows
          buildUrl={buildUrl}
          busy={busy}
          limit={limit}
          noResultsMessage="No audit logs found."
          page={page}
          pageCount={pageCount}
          paramKey="audit"
          rowCount={total}
          table={table}
        />
      ) : failed ? null : (
        <Skeleton className="h-96" />
      )}
    </div>
  );
}

// ─── Inspect panel ────────────────────────────────────────────────────────────

function AuditInspect({ item }: { item: AuditLogItem }) {
  const actorQ = useQuery({
    enabled: Boolean(item.actorEntityId),
    queryKey: ["audit-inspect-actor", item.actorEntityId],
    queryFn: ({ signal }) =>
      graphqlClient<{ entity: { id: string; name: string; kind: string } }>({
        query: AUDIT_INSPECT_ENTITY_QUERY,
        variables: { id: item.actorEntityId },
        signal,
      }),
    staleTime: 60_000,
  });
  const targetEntityQ = useQuery({
    enabled: item.targetKind === "entity" && Boolean(item.targetId),
    queryKey: ["audit-inspect-target-entity", item.targetId],
    queryFn: ({ signal }) =>
      graphqlClient<{ entity: { id: string; name: string; kind: string } }>({
        query: AUDIT_INSPECT_ENTITY_QUERY,
        variables: { id: item.targetId },
        signal,
      }),
    staleTime: 60_000,
  });
  const tenantQ = useQuery({
    enabled: Boolean(item.tenantId),
    queryKey: ["audit-inspect-tenant", item.tenantId],
    queryFn: ({ signal }) =>
      graphqlClient<{ tenant: { id: string; name: string } }>({
        query: AUDIT_INSPECT_TENANT_QUERY,
        variables: { id: item.tenantId },
        signal,
      }),
    staleTime: 60_000,
  });

  const actorName = actorQ.data?.entity
    ? `${actorQ.data.entity.name} (${actorQ.data.entity.kind})`
    : (item.actorEntityId ?? null);
  const targetName = targetEntityQ.data?.entity
    ? `${targetEntityQ.data.entity.name} (${targetEntityQ.data.entity.kind})`
    : item.targetId
      ? item.targetKind
        ? `${item.targetKind}:${item.targetId}`
        : item.targetId
      : null;
  const tenantName = tenantQ.data?.tenant.name ?? item.tenantId;

  return (
    <div className="grid gap-3 px-4 pb-6">
      <Field label="ID">
        <CopyableId id={item.id} />
      </Field>

      <Field label="Event">
        <span className="font-mono text-xs">{item.event}</span>
      </Field>

      <Field label="Outcome">
        <StatusBadge value={item.outcome} />
      </Field>

      <Field label="Actor">
        {actorName ? (
          <span className="text-sm">{actorName}</span>
        ) : (
          <span className="text-sm text-muted-foreground">—</span>
        )}
      </Field>

      <Field label="Target">
        {targetName ? (
          <span className="break-all text-sm">{targetName}</span>
        ) : (
          <span className="text-sm text-muted-foreground">—</span>
        )}
      </Field>

      <Field label="Tenant">
        {item.tenantId ? (
          <span className="text-sm">{tenantName}</span>
        ) : (
          <span className="text-sm text-muted-foreground">—</span>
        )}
      </Field>

      <Field label="Time">
        <DisplayTimeCell time={item.createdAt} />
      </Field>

      <Field label="Details">
        <JsonEditor
          value={JSON.stringify(item.details, null, 2)}
          className="[&_.cm-editor]:min-h-16"
        />
      </Field>
    </div>
  );
}

function Field({
  label,
  children,
}: {
  label: string;
  children: React.ReactNode;
}) {
  return (
    <div className="grid gap-1 rounded-lg border bg-background p-3">
      <div className="text-xs font-medium uppercase text-muted-foreground">
        {label}
      </div>
      <div>{children}</div>
    </div>
  );
}

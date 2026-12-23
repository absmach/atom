"use client";

import { DeleteRecord, EditRecord, NewRecord } from "@atom/records";
import {
  accessQuery,
  type Caller,
  listQuery,
  RecordsProvider,
  recordQuery,
  recordsOver,
  useRecords,
} from "@atom/records/client";
import {
  type AppModel,
  type AppModels,
  type AppRecord,
  type Cursor,
  cursorAfter,
  defaultSort,
  fieldLabel,
  namedReferences,
  tableFields,
} from "@atom/records/model";
import { Reach } from "@atom/records/reach";
import { Sets } from "@atom/records/sets";
import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Button } from "@atom/ui/button";
import { useNavigation } from "@atom/ui/navigation";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@atom/ui/sheet";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@atom/ui/table";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { ChevronLeft, ChevronRight, Plus } from "lucide-react";
import * as React from "react";
import { FieldValue } from "@/components/app-data/field-value";
import { useTenant } from "@/components/app-shell/tenant-provider";
import { atomFetch } from "@/lib/auth/session";
import { tenantQueryValue } from "@/lib/tenant/context";

const PAGE_SIZE = 20;
const REFRESH_MS = 5_000;
/** Counting every record is the costly part of a list: it is done less often. */
const COUNT_MS = 30_000;
const ANY = "__any__";

export function AppDataPage({ caller }: { caller?: Caller }) {
  const { selection } = useTenant();
  const tenantId = tenantQueryValue(selection);
  const { pathname, search, navigate } = useNavigation();
  const wanted = search.get("model");
  const client = React.useMemo(
    () =>
      recordsOver(
        "atom",
        tenantId,
        (path, init) => atomFetch(`/app/${path}`, init),
        caller,
      ),
    [tenantId, caller],
  );

  const { data, error } = useQuery({
    queryKey: ["app-models"],
    queryFn: ({ signal }) => client.request<AppModels>("models", { signal }),
    staleTime: 60_000,
  });

  if (error)
    return <Problem title="The app's models are unavailable" error={error} />;
  if (!data) return null;

  const models = data.items.filter((m) => !m.built_in);
  const model = models.find((m) => m.name === wanted) ?? models[0];
  if (!model)
    return (
      <Alert>
        <AlertTitle>No models</AlertTitle>
        <AlertDescription>
          The app Atom runs has no models of its own.
        </AlertDescription>
      </Alert>
    );

  return (
    <RecordsProvider value={client}>
      <nav aria-label="Models" className="flex flex-wrap gap-2">
        {models.map((m) => (
          <Button
            key={m.name}
            size="sm"
            variant={m.name === model.name ? "default" : "outline"}
            aria-current={m.name === model.name ? "page" : undefined}
            onClick={() =>
              navigate(`${pathname}?model=${encodeURIComponent(m.name)}`)
            }
          >
            {fieldLabel(m.name)}
          </Button>
        ))}
      </nav>
      {model.in_tenant && !tenantId ? (
        <Alert>
          <AlertTitle>Pick a tenant</AlertTitle>
          <AlertDescription>
            These records belong to a tenant. Choose one at the top of the
            sidebar.
          </AlertDescription>
        </Alert>
      ) : (
        <ModelRecords
          key={`${model.name}:${tenantId}`}
          model={model}
          models={data.items}
        />
      )}
    </RecordsProvider>
  );
}

function ModelRecords({
  model,
  models,
}: {
  model: AppModel;
  models: AppModel[];
}) {
  const client = useRecords();
  const [adding, setAdding] = React.useState(false);
  const [filters, setFilters] = React.useState<Record<string, string>>({});
  // Where each page after the first starts.
  const [cursors, setCursors] = React.useState<Cursor[]>([]);
  const [inspected, setInspected] = React.useState<AppRecord | null>(null);

  const sort = defaultSort(model);
  const where = Object.entries(filters).map(([field, value]) => ({
    field,
    op: "eq",
    value,
  }));
  const records = listQuery(client, model.name, {
    joins: namedReferences(model, models),
    filters: where,
    sort,
    // One more than is shown, to know whether there is a next page.
    limit: PAGE_SIZE + 1,
    after: cursors.at(-1),
    total: false,
  });
  const { data, error, isPlaceholderData } = useQuery({
    ...records,
    placeholderData: keepPreviousData,
    // Others write records too: show their changes without a reload.
    refetchInterval: REFRESH_MS,
  });
  const count = useQuery({
    ...listQuery(client, model.name, { filters: where, limit: 1 }),
    placeholderData: keepPreviousData,
    refetchInterval: COUNT_MS,
  });

  if (error)
    return <Problem title="The records are unavailable" error={error} />;

  const fields = tableFields(model);
  const items = (data?.items ?? []).slice(0, PAGE_SIZE);
  const more = (data?.items.length ?? 0) > PAGE_SIZE;
  const total = count.data?.total;
  const before = cursors.length * PAGE_SIZE;
  const last = items.at(-1);

  return (
    <div className="grid gap-4">
      <div className="flex flex-wrap gap-2">
        {model.fields
          .filter((f) => f.type === "enum")
          .map((f) => (
            <Select
              key={f.name}
              value={filters[f.name] ?? ANY}
              onValueChange={(value) => {
                const { [f.name]: _, ...rest } = filters;
                setFilters(value === ANY ? rest : { ...rest, [f.name]: value });
                setCursors([]);
              }}
            >
              <SelectTrigger aria-label={fieldLabel(f.name)} className="w-44">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={ANY}>{fieldLabel(f.name)}: any</SelectItem>
                {f.values?.map((value) => (
                  <SelectItem key={value} value={value}>
                    {value}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          ))}
        {model.atoms_own ? null : (
          <Button
            variant="outline"
            className="ml-auto"
            onClick={() => setAdding(true)}
          >
            <Plus /> New {fieldLabel(model.name).toLowerCase()}
          </Button>
        )}
      </div>

      <div className="overflow-x-auto rounded-md border bg-card">
        <Table>
          <TableHeader>
            <TableRow>
              {fields.map((f) => (
                <TableHead key={f.name}>{fieldLabel(f.name)}</TableHead>
              ))}
              <TableHead>
                <span className="sr-only">Actions</span>
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {items.map((record) => (
              <TableRow key={record.id}>
                {fields.map((f) => (
                  <TableCell key={f.name}>
                    <FieldValue field={f} record={record} />
                  </TableCell>
                ))}
                <TableCell className="text-right">
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() => setInspected(record)}
                  >
                    Inspect
                  </Button>
                </TableCell>
              </TableRow>
            ))}
            {items.length === 0 ? (
              <TableRow>
                <TableCell
                  colSpan={fields.length + 1}
                  className="h-24 text-center text-muted-foreground"
                >
                  {data ? "No records you may read." : "Loading…"}
                </TableCell>
              </TableRow>
            ) : null}
          </TableBody>
        </Table>
      </div>

      <div className="flex items-center justify-between text-sm text-muted-foreground">
        <span>
          {items.length > 0
            ? `${before + 1}–${before + items.length} of ${total ?? "…"}`
            : null}
        </span>
        <div className="flex gap-1">
          <Button
            size="icon"
            variant="outline"
            aria-label="Previous page"
            disabled={cursors.length === 0 || isPlaceholderData}
            onClick={() => setCursors(cursors.slice(0, -1))}
          >
            <ChevronLeft />
          </Button>
          <Button
            size="icon"
            variant="outline"
            aria-label="Next page"
            disabled={!last || !more || isPlaceholderData}
            onClick={() =>
              last && setCursors([...cursors, cursorAfter(last, sort)])
            }
          >
            <ChevronRight />
          </Button>
        </div>
      </div>

      <Sheet
        open={Boolean(inspected)}
        onOpenChange={(open) => !open && setInspected(null)}
      >
        <SheetContent className="w-full overflow-y-auto sm:w-[min(90vw,48rem)]! sm:max-w-lg!">
          <SheetHeader>
            <SheetTitle>{fieldLabel(model.name)}</SheetTitle>
            <SheetDescription className="font-mono text-xs">
              {inspected?.id}
            </SheetDescription>
          </SheetHeader>
          {inspected ? (
            <Inspected
              key={inspected.id}
              model={model}
              models={models}
              listed={inspected}
              onGone={() => setInspected(null)}
            />
          ) : null}
        </SheetContent>
      </Sheet>
      <Sheet open={adding} onOpenChange={setAdding}>
        <SheetContent className="w-full overflow-y-auto sm:w-[min(90vw,48rem)]! sm:max-w-lg!">
          <SheetHeader>
            <SheetTitle>New {fieldLabel(model.name).toLowerCase()}</SheetTitle>
            <SheetDescription>
              The app's rules decide on it once you create it.
            </SheetDescription>
          </SheetHeader>
          <div className="px-4 pb-4">
            <NewRecord
              model={model}
              models={models}
              onDone={(record) => {
                setAdding(false);
                setInspected(record);
              }}
            />
          </div>
        </SheetContent>
      </Sheet>
    </div>
  );
}

/** A record in full, and what the caller may do with it. */
function Inspected({
  model,
  models,
  listed,
  onGone,
}: {
  model: AppModel;
  models: AppModel[];
  listed: AppRecord;
  onGone: () => void;
}) {
  const client = useRecords();
  const one = useQuery({
    ...recordQuery(
      client,
      model.name,
      listed.id,
      namedReferences(model, models),
    ),
    initialData: listed,
  });
  const record = one.data;
  const [editing, setEditing] = React.useState(false);
  const { data: access } = useQuery(accessQuery(client, model.name, listed.id));
  const may = (action: string) =>
    access?.actions.some((a) => a.action === action && a.allowed);
  const deletable = !model.atoms_own && may("delete");
  if (!record)
    return (
      <p className="px-4 text-sm">
        This record is gone, or you may no longer read it.
      </p>
    );
  if (editing && access)
    return (
      <div className="px-4 pb-4">
        <EditRecord
          model={model}
          models={models}
          record={record}
          access={access}
          onDone={() => setEditing(false)}
        />
      </div>
    );
  return (
    <div className="grid gap-3 px-4 pb-4">
      {may("update") || deletable ? (
        <div className="flex gap-2">
          {may("update") ? (
            <Button size="sm" onClick={() => setEditing(true)}>
              Edit
            </Button>
          ) : null}
          {deletable ? (
            <DeleteRecord model={model} record={record} onDone={onGone} />
          ) : null}
        </div>
      ) : null}
      <dl className="grid gap-3">
        {model.fields.map((f) => (
          <div key={f.name} className="rounded-md border p-3">
            <dt className="mb-1 text-xs text-muted-foreground">
              {fieldLabel(f.name)}
            </dt>
            <dd className="text-sm">
              <FieldValue field={f} record={record} full />
            </dd>
          </div>
        ))}
      </dl>
      {access ? (
        <>
          <Sets model={model} models={models} record={record} access={access} />
          <Reach model={model} models={models} id={record.id} access={access} />
        </>
      ) : null}
    </div>
  );
}

function Problem({ title, error }: { title: string; error: Error }) {
  return (
    <Alert variant="destructive">
      <AlertTitle>{title}</AlertTitle>
      <AlertDescription>{error.message}</AlertDescription>
    </Alert>
  );
}

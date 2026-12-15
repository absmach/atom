"use client";

import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import * as React from "react";
import { FieldValue } from "@/components/app-data/field-value";
import { useTenant } from "@/components/app-shell/tenant-provider";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@/components/ui/sheet";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import {
  type AppModel,
  type AppModels,
  type AppRecord,
  type AppRecords,
  appRequest,
  type Cursor,
  cursorAfter,
  defaultSort,
  fieldLabel,
  namedReferences,
  tableFields,
} from "@/lib/app-data";
import { tenantQueryValue } from "@/lib/tenant/context";

const PAGE_SIZE = 20;
const REFRESH_MS = 5_000;
const ANY = "__any__";

export function AppDataPage() {
  const { selection } = useTenant();
  const tenantId = tenantQueryValue(selection);
  const router = useRouter();
  const pathname = usePathname();
  const wanted = useSearchParams().get("model");

  const { data, error } = useQuery({
    queryKey: ["app-models"],
    queryFn: ({ signal }) => appRequest<AppModels>("models", { signal }),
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
    <>
      <nav aria-label="Models" className="flex flex-wrap gap-2">
        {models.map((m) => (
          <Button
            key={m.name}
            size="sm"
            variant={m.name === model.name ? "default" : "outline"}
            aria-current={m.name === model.name ? "page" : undefined}
            onClick={() =>
              router.push(`${pathname}?model=${encodeURIComponent(m.name)}`)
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
          tenantId={tenantId}
        />
      )}
    </>
  );
}

function ModelRecords({
  model,
  models,
  tenantId,
}: {
  model: AppModel;
  models: AppModel[];
  tenantId: string | null;
}) {
  const [filters, setFilters] = React.useState<Record<string, string>>({});
  // Where each page after the first starts.
  const [cursors, setCursors] = React.useState<Cursor[]>([]);
  const [inspected, setInspected] = React.useState<AppRecord | null>(null);

  const sort = defaultSort(model);
  const body = {
    model: model.name,
    tenant_id: tenantId ?? undefined,
    joins: namedReferences(model, models),
    filters: Object.entries(filters).map(([field, value]) => ({
      field,
      op: "eq",
      value,
    })),
    sort,
    limit: PAGE_SIZE,
    after: cursors.at(-1),
    total: true,
  };
  const { data, error, isPlaceholderData } = useQuery({
    queryKey: ["app-records", body],
    queryFn: ({ signal }) => appRequest<AppRecords>("list", { body, signal }),
    placeholderData: keepPreviousData,
    // Others write records too: show their changes without a reload.
    refetchInterval: REFRESH_MS,
  });

  if (error)
    return <Problem title="The records are unavailable" error={error} />;

  const fields = tableFields(model);
  const items = data?.items ?? [];
  const total = data?.total ?? 0;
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
            ? `${before + 1}–${before + items.length} of ${total}`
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
            disabled={
              !last || before + items.length >= total || isPlaceholderData
            }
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
            <dl className="grid gap-3 px-4 pb-4">
              {model.fields.map((f) => (
                <div key={f.name} className="rounded-md border p-3">
                  <dt className="mb-1 text-xs text-muted-foreground">
                    {fieldLabel(f.name)}
                  </dt>
                  <dd className="text-sm">
                    <FieldValue field={f} record={inspected} full />
                  </dd>
                </div>
              ))}
            </dl>
          ) : null}
        </SheetContent>
      </Sheet>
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

import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import { cn } from "@atom/ui/cn";
import { Label } from "@atom/ui/label";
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
import { Check, X } from "lucide-react";
import * as React from "react";
import { type Decision, Failure, TraceTree, useRules } from "./access-rules";
import { useEmbedded } from "./embedded";
import { ask } from "./server";
import { useWork } from "./work";

type Case = {
  caller: string;
  tenant: number | null;
  model: string;
  id: number;
  action: string;
  field: string | null;
  custom?: string;
  expect: boolean;
  why: string | null;
};

type Suite =
  | { missing: string }
  | {
      missing?: undefined;
      ok: boolean[];
      failing: number;
      /** How many calls to operations there are, which Atom makes. */
      calls: number;
      callers: [string, string][];
      tenants: [number | null, string][];
      run: {
        results: { case: Case; decision: Decision }[];
        listed: ListCase[];
        lists: ListCheck[];
        sql_error: string | null;
      };
    };

type ListCase = {
  case: { caller: string; model: string; search?: string; expect: number[] };
  found: number[];
  passed: boolean;
};

type ListCheck = {
  caller: string;
  tenant: number | null;
  model: string;
  expected: number[];
  listed: number[];
  passed: boolean;
};

/** The project's own examples of who may do what, and the data they are
 * about. */
export function Tests() {
  const { data, error } = useRules<Suite>("tests");
  const [only, setOnly] = React.useState(false);
  const embedded = useEmbedded();
  if (error) return <Failure error={error} />;
  if (!data) return null;
  if (data.missing !== undefined)
    return <Failure error={Error(data.missing)} />;
  const { run, ok, failing } = data;
  const lists = run.lists.filter((l) => !l.passed);
  const listed = run.listed.filter((l) => !l.passed);
  // Those that fail come first.
  const cases = run.results
    .map((r, i) => ({ ...r, ok: ok[i] }))
    .toSorted((a, b) => Number(a.ok) - Number(b.ok))
    .filter((c) => !only || !c.ok);
  const passing = ok.filter(Boolean).length;
  return (
    <div className="grid gap-6">
      <section className="grid gap-2">
        <h2 className="flex items-center gap-2 font-semibold">
          Tests
          <Badge variant={failing ? "destructive" : "secondary"}>
            {failing ? `${failing} fail` : `${ok.length} pass`}
          </Badge>
          {failing && passing ? (
            <Button
              size="xs"
              variant={only ? "secondary" : "ghost"}
              aria-pressed={only}
              className="ml-auto font-normal"
              onClick={() => setOnly(!only)}
            >
              {only ? `Show all ${ok.length}` : `Only the ${failing} that fail`}
            </Button>
          ) : null}
        </h2>
        {run.sql_error ? (
          <p className="text-sm text-destructive">
            They could not run in SQL: {run.sql_error}
          </p>
        ) : null}
        <ul className="divide-y rounded-lg border bg-card">
          {cases.map(({ case: c, decision, ok }, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: two cases may be the same
            <li key={i}>
              <details>
                <summary className="cursor-pointer px-4 py-2 text-sm">
                  <Mark ok={ok} /> {c.caller} {c.expect ? "may" : "may not"}{" "}
                  {c.custom ?? c.action} {c.model}#{c.id}
                  {c.field ? `.${c.field}` : ""}
                  <span className="text-muted-foreground">
                    {c.tenant === null ? "" : ` in #${c.tenant}`}
                    {c.why ? ` · ${c.why}` : ""}
                  </span>
                </summary>
                <div className="border-t bg-muted/40 px-4 py-3">
                  <TraceTree trace={decision.trace} />
                </div>
              </details>
            </li>
          ))}
          {listed.map((l) => (
            <li key={JSON.stringify(l.case)} className="px-4 py-2 text-sm">
              <Mark ok={false} /> {l.case.caller} lists {l.case.model}{" "}
              {l.found.join(", ") || "none"}, not{" "}
              {l.case.expect.join(", ") || "none"}
            </li>
          ))}
          {lists.map((l) => (
            <li
              key={`${l.caller} ${l.tenant} ${l.model}`}
              className="px-4 py-2 text-sm"
            >
              <Mark ok={false} /> In SQL, {l.caller} lists {l.model}{" "}
              {l.listed.join(", ") || "none"}, not{" "}
              {l.expected.join(", ") || "none"}
            </li>
          ))}
        </ul>
      </section>
      {data.calls > 0 && !embedded ? <Calls of={data.calls} /> : null}
      {data.callers.length > 0 ? (
        <TestData callers={data.callers} tenants={data.tenants} />
      ) : null}
    </div>
  );
}

type Call = {
  call: { caller: string; operation: string; id: number; why?: string };
  /** `done`, or the status and the words of the refusal. */
  answer: string;
  /** What is not as the test says. */
  wrong: string[];
};

/** The calls to the app's operations. They take a container of Atom, so they
 * come after the rest. */
function Calls({ of }: { of: number }) {
  const {
    data: response,
    error,
    isFetching,
  } = useRules<{ results: Call[] }>("tests/calls");
  const data = error || isFetching ? undefined : response;
  const results = data?.results ?? [];
  const failing = results.filter((r) => r.wrong.length > 0).length;
  return (
    <section className="grid gap-2">
      <h2 className="flex items-center gap-2 font-semibold">
        Calls to operations
        {data ? (
          <Badge variant={failing ? "destructive" : "secondary"}>
            {results.length !== of
              ? `${results.length} of ${of} results · ${failing} fail`
              : failing
                ? `${failing} fail`
                : `${results.length} pass`}
          </Badge>
        ) : null}
      </h2>
      {error ? <Failure error={error} /> : null}
      {!data && !error ? (
        <p className="text-sm text-muted-foreground">Atom makes them…</p>
      ) : null}
      {data ? (
        <ul className="divide-y rounded-lg border bg-card">
          {results
            .toSorted((a, b) => b.wrong.length - a.wrong.length)
            .map(({ call, answer, wrong }, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: two calls may be the same
              <li key={i} className="px-4 py-2 text-sm">
                <Mark ok={wrong.length === 0} /> {call.caller} calls{" "}
                {call.operation} on #{call.id}
                <span className="text-muted-foreground">
                  {` · ${answer}`}
                  {call.why ? ` · ${call.why}` : ""}
                </span>
                {wrong.map((why) => (
                  <p key={why} className="text-destructive">
                    {why}
                  </p>
                ))}
              </li>
            ))}
        </ul>
      ) : null}
    </section>
  );
}

function Mark({ ok }: { ok: boolean }) {
  const Icon = ok ? Check : X;
  return (
    <Icon
      aria-label={ok ? "Passes" : "Fails"}
      className={cn(
        "mr-1 inline size-4 align-text-bottom",
        ok ? "text-emerald-700 dark:text-emerald-400" : "text-destructive",
      )}
    />
  );
}

type Grid = [
  string,
  { id: number; label: string; cells: [string, boolean, boolean][] }[],
][];

/** What a caller of the test data may do with every record of it. */
function TestData({
  callers,
  tenants,
}: {
  callers: [string, string][];
  tenants: [number | null, string][];
}) {
  const embedded = useEmbedded();
  const [caller, setCaller] = React.useState(callers[0][0]);
  const [tenant, setTenant] = React.useState(String(tenants[0][0]));
  const [picked, setPicked] = React.useState<{
    model: string;
    id: number;
    action: string;
  } | null>(null);
  const who = { caller, tenant: tenant === "null" ? null : Number(tenant) };
  const { data, error } = useQuery({
    queryKey: ["rules", "answers", who],
    queryFn: ({ signal }) => ask<Grid>("/tests/answers", { body: who, signal }),
    retry: false,
  });
  const actions = data?.[0]?.[1][0]?.cells.map(([a]) => a) ?? [];
  return (
    <section className="grid gap-3">
      <h2 className="font-semibold">The test data</h2>
      <div className="flex flex-wrap gap-3">
        <Pick label="Who" value={caller} of={callers} onPick={setCaller} />
        <Pick
          label="Working in"
          value={tenant}
          of={tenants.map(([id, name]) => [String(id), name])}
          onPick={setTenant}
        />
      </div>
      {error ? <Failure error={error} /> : null}
      {data?.length === 0 ? (
        <p className="text-sm text-muted-foreground">No records here.</p>
      ) : null}
      {data?.length ? (
        <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,1fr)_22rem]">
          <div className="rounded-lg border bg-card">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Record</TableHead>
                  {actions.map((a) => (
                    <TableHead key={a}>{a}</TableHead>
                  ))}
                </TableRow>
              </TableHeader>
              <TableBody>
                {data.flatMap(([model, rows]) =>
                  rows.map((r) => (
                    <TableRow key={`${model}#${r.id}`}>
                      <TableCell>
                        {model}#{r.id}{" "}
                        <span className="text-muted-foreground">{r.label}</span>
                      </TableCell>
                      {r.cells.map(([action, yes]) => (
                        <TableCell key={action}>
                          <Button
                            size="xs"
                            variant={yes ? "secondary" : "ghost"}
                            aria-label={`${yes ? "May" : "May not"} ${action} ${model}#${r.id}: why`}
                            onClick={() =>
                              setPicked({ model, id: r.id, action })
                            }
                          >
                            {yes ? "Yes" : "No"}
                          </Button>
                        </TableCell>
                      ))}
                    </TableRow>
                  )),
                )}
              </TableBody>
            </Table>
          </div>
          {picked ? (
            <Why asked={{ ...who, ...picked }} />
          ) : (
            <p className="p-2 text-sm text-muted-foreground">
              Choose an answer to see why
              {embedded ? "" : ", and to keep it as a test"}.
            </p>
          )}
        </div>
      ) : null}
    </section>
  );
}

function Pick({
  label,
  value,
  of,
  onPick,
}: {
  label: string;
  value: string;
  of: [string, string][];
  onPick: (value: string) => void;
}) {
  const id = React.useId();
  return (
    <div className="grid w-64 grid-cols-1 gap-1.5">
      <Label htmlFor={id}>{label}</Label>
      <Select value={value} onValueChange={onPick}>
        <SelectTrigger id={id} className="w-full">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {of.map(([v, name]) => (
            <SelectItem key={v} value={v}>
              {name}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}

function Why({
  asked,
}: {
  asked: {
    caller: string;
    tenant: number | null;
    model: string;
    id: number;
    action: string;
  };
}) {
  const { data, error } = useQuery({
    queryKey: ["rules", "why", asked],
    queryFn: ({ signal }) =>
      ask<{
        decision: Decision;
        cedar: { allowed: boolean; reasons: string[] };
      }>("/explain", { body: asked, signal }),
    retry: false,
  });
  const save = useWork(
    (expect: boolean) => ask("/tests/case", { body: { ...asked, expect } }),
    () => "Kept in access.tests.toml",
  );
  const embedded = useEmbedded();
  if (error) return <Failure error={error} />;
  if (!data) return null;
  const { allowed, trace } = data.decision;
  return (
    <aside className="grid gap-3 rounded-lg border bg-card p-4">
      <h3 className="text-sm font-semibold">
        {asked.caller} {allowed ? "may" : "may not"} {asked.action}{" "}
        {asked.model}#{asked.id}
      </h3>
      <TraceTree trace={trace} />
      {data.cedar.reasons.length ? (
        <p className="text-xs break-words text-muted-foreground">
          {data.cedar.reasons.join(", ")}
        </p>
      ) : null}
      {data.cedar.allowed === allowed ? null : (
        <p className="text-sm text-destructive">Cedar answers otherwise.</p>
      )}
      <div className="flex flex-wrap gap-2" hidden={embedded}>
        <Button
          size="sm"
          disabled={save.isPending}
          onClick={() => save.mutate(allowed)}
        >
          Save as a test
        </Button>
        <Button
          size="sm"
          variant="outline"
          disabled={save.isPending}
          title="A test that fails until the rules change"
          onClick={() => save.mutate(!allowed)}
        >
          It should be {allowed ? "no" : "yes"}
        </Button>
      </div>
    </aside>
  );
}

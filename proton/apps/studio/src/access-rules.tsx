import { Button } from "@atom/ui/button";
import { Checkbox } from "@atom/ui/checkbox";
import { cn } from "@atom/ui/cn";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@atom/ui/table";
import { useQuery } from "@tanstack/react-query";
import { ChevronRight, Copy } from "lucide-react";
import * as React from "react";
import { AskAgent } from "./ask-agent";
import { copy } from "./copy";
import { ask } from "./server";
import { FILL, type Status, StatusChip, StatusIcon } from "./status";

export function useRules<T>(name: string) {
  return useQuery({
    queryKey: ["rules", name],
    queryFn: ({ signal }) => ask<T>(`/${name}`, { signal }),
    retry: false,
  });
}

/** Why there is nothing to see: the rules do not compile, most often. */
export function Failure({ error }: { error: Error }) {
  return (
    <p role="alert" className="text-sm whitespace-pre-wrap text-destructive">
      {error.message}
    </p>
  );
}

type Cell = {
  model: string;
  target: string;
  role: string;
  kind: "always" | "never" | "conditional" | "unknown";
  condition: string | null;
};
/** Actions, and when they are allowed; null is always. What everyone may can
 * be other for some roles, of whom it is said by itself. */
export type May = { when: string | null; actions: string[]; except: string[] };
export type Matrix = {
  roles: string[];
  cells: Cell[];
  /** The same in words, of the app's own models. */
  said: { model: string; who: [role: string, may: May[]][] }[];
};

/** What each role may do with each model, in every case there can be. */
export function Roles() {
  const { data, error } = useRules<Matrix>("matrix");
  const [all, setAll] = React.useState(false);
  if (error) return <Failure error={error} />;
  if (!data) return null;
  /** A field that says nothing its record does not, for any role. */
  const repeats = (of: Cell[], cells: Cell[]) => {
    const [action, field] = of[0].target.split(" .");
    const record = cells.filter((r) => r.target === action);
    return (
      !!field &&
      of.every(
        (c, i) =>
          c.kind === record[i]?.kind && c.condition === record[i].condition,
      )
    );
  };
  const models = Map.groupBy(data.cells, (c) => c.model);
  return (
    <div className="grid gap-3">
      <label htmlFor="all-fields" className="flex items-center gap-2 text-sm">
        <Checkbox
          id="all-fields"
          checked={all}
          onCheckedChange={(on) => setAll(on === true)}
        />
        Also the fields with the same answers as their record
      </label>
      {/* The roles, the model and the action stay while the rest moves. */}
      <div className="max-h-[calc(100dvh-10rem)] overflow-auto rounded-lg border bg-card *:data-[slot=table-container]:overflow-visible">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead className="sticky top-0 left-0 z-40 bg-card">
                May
              </TableHead>
              {data.roles.map((c) => (
                <TableHead key={c} className="sticky top-0 z-30 bg-card">
                  {c}
                </TableHead>
              ))}
            </TableRow>
          </TableHeader>
          <TableBody>
            {[...models].map(([model, cells]) => (
              <React.Fragment key={model}>
                <TableRow>
                  <TableCell
                    colSpan={data.roles.length + 1}
                    className="sticky top-8 z-20 bg-muted"
                  >
                    <span className="sticky left-3 font-semibold">{model}</span>
                  </TableCell>
                </TableRow>
                {[...Map.groupBy(cells, (c) => c.target)]
                  .filter(([, of]) => all || !repeats(of, cells))
                  .map(([target, of]) => (
                    <TableRow key={target}>
                      <TableCell className="sticky left-0 z-10 border-r bg-card align-top">
                        {target}
                      </TableCell>
                      {data.roles.map((c, i) => (
                        <TableCell key={c} className="align-top">
                          <MatrixCell cell={of[i]} />
                        </TableCell>
                      ))}
                    </TableRow>
                  ))}
              </React.Fragment>
            ))}
          </TableBody>
        </Table>
      </div>
    </div>
  );
}

function MatrixCell({ cell }: { cell?: Cell }) {
  if (!cell || cell.kind === "never")
    return <StatusChip status="none">No</StatusChip>;
  if (cell.kind === "always") return <StatusChip status="good">Yes</StatusChip>;
  if (cell.kind === "unknown")
    return <StatusChip status="bad">Not known</StatusChip>;
  return (
    <span className="grid max-w-72 justify-items-start gap-1 whitespace-normal">
      <StatusChip status="wait">When</StatusChip>
      <code className="text-xs break-words text-muted-foreground">
        {cell.condition}
      </code>
    </span>
  );
}

type Trace = { label: string; value: boolean; children?: Trace[] };
export type Decision = { allowed: boolean; trace: Trace };
type Ent = { model: string; id: number };
export type World = {
  records: Record<string, Record<string, Record<string, unknown>>>;
};
type Asked = {
  caller: Ent;
  tenant: number | null;
  roles: string[];
  member: boolean;
};
export type Finding = {
  id: string;
  model: string;
  title: string;
  message: string;
  millis: number;
  /** What the solver was asked. */
  smt: string;
  status: "proved" | "refuted" | "unknown" | "skipped";
  counterexample: {
    decoded: { world: World; after: World | null; req: Asked };
    steps: { label: string; expected: boolean; decision: Decision }[];
    replay_agrees: boolean;
    cedar_agrees: boolean;
  } | null;
};

type Kind = Finding["status"];
/** The worst first. */
const KINDS: { kind: Kind; said: string; status: Status }[] = [
  { kind: "refuted", said: "Broken", status: "bad" },
  { kind: "unknown", said: "Not known", status: "wait" },
  { kind: "skipped", said: "Skipped", status: "quiet" },
  { kind: "proved", said: "Proved", status: "good" },
];

/** What holds of the rules whatever the data is, and where it does not, an
 * example of it. */
export function Proofs() {
  const { data, error, isFetching } = useRules<{
    solver: string;
    findings: Finding[];
  }>("checks");
  const [only, setOnly] = React.useState<Kind | null>(null);
  if (error) return <Failure error={error} />;
  if (!data)
    return (
      <p className="animate-wait text-sm text-muted-foreground">
        Proving the rules…
      </p>
    );
  const by = Map.groupBy(data.findings, (f) => f.status);
  const kinds = KINDS.filter((k) => by.has(k.kind));
  const shown = kinds.filter((k) => !only || !by.has(only) || k.kind === only);
  const spent = data.findings.reduce((n, f) => n + f.millis, 0);
  const asked = data.findings.length - (by.get("skipped")?.length ?? 0);
  const proved = by.get("proved")?.length ?? 0;
  return (
    <div className="grid gap-5">
      <section
        aria-label="All checks"
        className="grid gap-3 rounded-lg border bg-card p-4"
      >
        <div className="flex items-center gap-2">
          <h2 className="grow font-semibold">
            {proved === asked
              ? `All ${asked} checks are proved`
              : `${proved} of ${asked} checks are proved`}
          </h2>
          <span className="text-xs text-muted-foreground">
            {isFetching
              ? "Proving again…"
              : `${data.solver}, ${spent < 1000 ? `${spent} ms` : `${(spent / 1000).toFixed(1)} s`} of solving`}
          </span>
        </div>
        <div
          aria-hidden
          className={cn(
            "flex h-2 gap-0.5 overflow-hidden rounded-full",
            isFetching && "animate-pulse",
          )}
        >
          {kinds.map(({ kind, status }) => (
            <span
              key={kind}
              className={cn("min-w-1.5", FILL[status])}
              style={{ flexGrow: by.get(kind)?.length }}
            />
          ))}
        </div>
        <div className="flex flex-wrap gap-2">
          {kinds.map(({ kind, said, status }) => (
            <button
              key={kind}
              type="button"
              aria-pressed={only === kind}
              title={only === kind ? "Show all" : `Show only these`}
              className="rounded-md ring-link aria-pressed:ring-2"
              onClick={() => setOnly(only === kind ? null : kind)}
            >
              <StatusChip status={status}>
                {said} {by.get(kind)?.length}
              </StatusChip>
            </button>
          ))}
        </div>
      </section>
      {shown.map(({ kind, said, status }) => (
        <section key={kind} className="grid gap-2">
          <h2 className="font-semibold">{said}</h2>
          {kind === "proved" ? (
            <Proved findings={by.get(kind) ?? []} />
          ) : (
            <ul className="grid gap-2">
              {by.get(kind)?.map((f) => (
                <li
                  key={f.id}
                  className="relative overflow-hidden rounded-lg border bg-card pl-1"
                >
                  <span
                    aria-hidden
                    className={cn(
                      "absolute inset-y-0 left-0 w-1",
                      FILL[status],
                    )}
                  />
                  <FindingRow finding={f} status={status} />
                </li>
              ))}
            </ul>
          )}
        </section>
      ))}
    </div>
  );
}

/** What holds needs no reading: a line for each model, and all of it inside. */
function Proved({ findings }: { findings: Finding[] }) {
  return (
    <div className="divide-y rounded-lg border bg-card">
      {[...Map.groupBy(findings, (f) => f.model)].map(([model, of]) => (
        <details key={model} className="group">
          <summary className="flex cursor-pointer items-center gap-2 px-4 py-2.5 text-sm">
            <ChevronRight className="size-4 text-muted-foreground transition-transform group-open:rotate-90" />
            <span className="grow font-medium">{model || "The app"}</span>
            <StatusChip status="good">{of.length}</StatusChip>
          </summary>
          <ul className="grid gap-1.5 px-4 pb-3 pl-10">
            {of.map((f) => (
              <li key={f.id} className="flex items-start gap-2 text-sm">
                <StatusIcon status="good" className="mt-0.5" />
                {f.title}
              </li>
            ))}
          </ul>
        </details>
      ))}
    </div>
  );
}

function FindingRow({
  finding: f,
  status,
}: {
  finding: Finding;
  status: Status;
}) {
  const example = f.counterexample;
  const about = (
    <span className="flex min-w-0 grow items-start gap-2">
      <StatusIcon status={status} className="mt-0.5" />
      <span className="grid min-w-0 gap-0.5">
        <span className="text-sm font-medium">{f.title}</span>
        <span className="text-sm text-muted-foreground">{f.message}</span>
      </span>
    </span>
  );
  const fix =
    f.status === "refuted" || f.status === "unknown" ? (
      <AskAgent task={{ task: "fix_check", id: f.id }}>
        Have the agent fix it
      </AskAgent>
    ) : null;
  if (!example) {
    return (
      <div className="flex items-center justify-between gap-3 px-4 py-2.5">
        {about} {fix}
      </div>
    );
  }
  return (
    <WithExample
      about={about}
      example={example}
      actions={
        <>
          {fix}
          <Button
            size="sm"
            variant="ghost"
            onClick={() => copy(f.smt, "Copied, for Z3 or another solver")}
          >
            <Copy /> Copy the solver's question
          </Button>
        </>
      }
    />
  );
}

/** A line that opens on a request it is true of. */
export function WithExample({
  about,
  example,
  actions,
}: {
  about: React.ReactNode;
  example: NonNullable<Finding["counterexample"]>;
  actions?: React.ReactNode;
}) {
  const { req, world, after } = example.decoded;
  return (
    <details className="group">
      <summary className="flex cursor-pointer items-start gap-2 px-4 py-2.5">
        {about}
        <span className="flex shrink-0 items-center gap-1 text-xs text-muted-foreground">
          Example
          <ChevronRight className="size-4 transition-transform group-open:rotate-90" />
        </span>
      </summary>
      <div className="grid gap-4 border-t bg-muted/40 px-4 py-3 text-sm">
        <p>
          For example, {req.caller.model}#{req.caller.id}{" "}
          {req.tenant === null ? "outside any tenant" : `in #${req.tenant}`},{" "}
          {req.member ? "a member" : "not a member"}
          {req.roles.length ? ` with ${req.roles.join(", ")}` : ""}:
        </p>
        <div className="grid gap-4 lg:grid-cols-2">
          <Records title={after ? "Before" : "Records"} world={world} />
          {after ? <Records title="After" world={after} /> : null}
        </div>
        {example.steps.map((s) => (
          <div key={s.label} className="grid gap-1">
            <h3 className="flex items-center gap-2 font-medium">
              {s.label}
              <StatusChip status={s.decision.allowed ? "good" : "bad"}>
                {s.decision.allowed ? "Allowed" : "Denied"}
              </StatusChip>
            </h3>
            <TraceTree trace={s.decision.trace} />
          </div>
        ))}
        {example.replay_agrees && example.cedar_agrees ? null : (
          <p className="text-destructive">
            The solver and Cedar do not agree on this example.
          </p>
        )}
        {actions ? <div className="flex gap-2">{actions}</div> : null}
      </div>
    </details>
  );
}

function Records({ title, world }: { title: string; world: World }) {
  return (
    <div className="grid content-start gap-1">
      <h3 className="font-medium">{title}</h3>
      <ul className="grid gap-1 font-mono text-xs">
        {Object.entries(world.records).flatMap(([model, of]) =>
          Object.entries(of).map(([id, fields]) => (
            <li key={`${model}#${id}`} className="break-words">
              {model}#{id}{" "}
              <span className="text-muted-foreground">
                {Object.entries(fields)
                  .map(([name, v]) => `${name}: ${said(v)}`)
                  .join(", ")}
              </span>
            </li>
          )),
        )}
      </ul>
    </div>
  );
}

function said(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(said).join(", ")}]`;
  if (value && typeof value === "object") {
    const { model, id } = value as Ent;
    return `${model}#${id}`;
  }
  return JSON.stringify(value);
}

export function TraceTree({ trace }: { trace: Trace }) {
  return (
    <ul className="grid gap-1 text-xs">
      <li className="grid gap-1">
        <span className="flex items-baseline gap-1.5">
          <StatusIcon
            status={trace.value ? "good" : "bad"}
            label={trace.value ? "True" : "False"}
            className="size-3 translate-y-0.5"
          />
          <span className="min-w-0 break-words">{trace.label}</span>
        </span>
        {trace.children?.length ? (
          <div className="grid gap-1 pl-4">
            {trace.children.map((t, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: the order is theirs
              <TraceTree key={i} trace={t} />
            ))}
          </div>
        ) : null}
      </li>
    </ul>
  );
}

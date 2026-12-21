import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import { Checkbox } from "@atom/ui/checkbox";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@atom/ui/table";
import { useQuery } from "@tanstack/react-query";
import { Check, Copy, X } from "lucide-react";
import * as React from "react";
import { AskAgent } from "./ask-agent";
import { copy } from "./copy";
import { ask } from "./server";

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
type Matrix = { roles: string[]; cells: Cell[] };

/** What each role may do with each model, in every case there can be. */
export function Roles() {
  const { data, error } = useRules<Matrix>("matrix");
  const [all, setAll] = React.useState(false);
  if (error) return <Failure error={error} />;
  if (!data) return null;
  /** A field that says nothing its record does not, for any role. */
  const repeats = (of: Cell[], cells: Cell[]) => {
    const [action, field] = of[0].target.split(" .");
    return (
      !!field &&
      of.every((c) => {
        const record = cells.find(
          (r) => r.target === action && r.role === c.role,
        );
        return c.kind === record?.kind && c.condition === record.condition;
      })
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
      <div className="overflow-x-auto rounded-lg border bg-card">
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>May</TableHead>
              {data.roles.map((r) => (
                <TableHead key={r}>{r}</TableHead>
              ))}
            </TableRow>
          </TableHeader>
          <TableBody>
            {[...models].map(([model, cells]) => (
              <React.Fragment key={model}>
                <TableRow className="bg-muted/50 hover:bg-muted/50">
                  <TableCell colSpan={data.roles.length + 1}>
                    <span className="font-semibold">{model}</span>
                  </TableCell>
                </TableRow>
                {[...Map.groupBy(cells, (c) => c.target)]
                  .filter(([, of]) => all || !repeats(of, cells))
                  .map(([target, of]) => (
                    <TableRow key={target}>
                      <TableCell>{target}</TableCell>
                      {data.roles.map((r) => (
                        <TableCell key={r} className="align-top">
                          <MatrixCell cell={of.find((c) => c.role === r)} />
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
    return <span className="text-muted-foreground">No</span>;
  if (cell.kind === "always") return <span className="font-medium">Yes</span>;
  if (cell.kind === "unknown") return <span>Not known</span>;
  return (
    <span className="block max-w-72 text-xs break-words whitespace-normal">
      When <code>{cell.condition}</code>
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
type Finding = {
  id: string;
  title: string;
  message: string;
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

const SAID = {
  refuted: "Broken",
  unknown: "Not known",
  skipped: "Not asked",
  proved: "Proved",
};

/** What holds of the rules whatever the data is, and where it does not, an
 * example of it. */
export function Proofs() {
  const { data, error } = useRules<{ solver: string; findings: Finding[] }>(
    "checks",
  );
  if (error) return <Failure error={error} />;
  if (!data)
    return <p className="text-sm text-muted-foreground">Proving the rules…</p>;
  const by = Map.groupBy(data.findings, (f) => f.status);
  return (
    <div className="grid gap-5">
      {(["refuted", "unknown", "skipped", "proved"] as const).map((status) => {
        const of = by.get(status);
        return of ? (
          <section key={status} className="grid gap-2">
            <h2 className="flex items-center gap-2 font-semibold">
              {SAID[status]} <Badge variant="secondary">{of.length}</Badge>
            </h2>
            <ul className="divide-y rounded-lg border bg-card">
              {of.map((f) => (
                <li key={f.id}>
                  <FindingRow finding={f} />
                </li>
              ))}
            </ul>
          </section>
        ) : null;
      })}
      <p className="text-xs text-muted-foreground">Proved by {data.solver}</p>
    </div>
  );
}

function FindingRow({ finding: f }: { finding: Finding }) {
  const example = f.counterexample;
  const about = (
    <span className="grid gap-0.5">
      <span className="text-sm">{f.title}</span>
      {f.status === "proved" ? null : (
        <span className="text-sm text-muted-foreground">{f.message}</span>
      )}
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
  const { req, world, after } = example.decoded;
  return (
    <details>
      <summary className="cursor-pointer list-item px-4 py-2.5 [&>span]:inline-grid [&>span]:align-top">
        {about}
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
            <h3 className="font-medium">
              {s.label}: {s.decision.allowed ? "allowed" : "denied"}
            </h3>
            <TraceTree trace={s.decision.trace} />
          </div>
        ))}
        {example.replay_agrees && example.cedar_agrees ? null : (
          <p className="text-destructive">
            The solver and Cedar do not agree on this example.
          </p>
        )}
        <div className="flex gap-2">
          {fix}
          <Button
            size="sm"
            variant="ghost"
            onClick={() => copy(f.smt, "Copied, for Z3 or another solver")}
          >
            <Copy /> Copy the solver's question
          </Button>
        </div>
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
  const Icon = trace.value ? Check : X;
  return (
    <ul className="grid gap-1 text-xs">
      <li className="grid gap-1">
        <span className="flex items-baseline gap-1.5">
          <Icon
            aria-label={trace.value ? "True" : "False"}
            className="size-3 shrink-0 translate-y-0.5 text-muted-foreground"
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

import { Button } from "@atom/ui/button";
import { Input } from "@atom/ui/input";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Failure } from "./access-rules";
import { ask } from "./server";
import { type Status, StatusIcon } from "./status";

type Report = {
  base: string | null;
  on: "postgres" | "sqlite" | null;
  ready: boolean;
  blocked: string[];
  access: { id: string; model: string; property: string; message: string }[];
  review: { text: string }[];
  approved: boolean;
  tables: { dialect: string; migrations: string[]; changes: string[] }[];
  operations: string[];
  settings: string[];
  contract: { text: string; breaks: boolean }[];
  checks: { name: string; passed: boolean; message: string }[];
  not_run: string[];
};

/** Whether the project may go out, compared with a Git revision. */
export function BeforeRelease() {
  const [base, setBase] = useState("main");
  const [checked, setChecked] = useState<string | null>(null);
  // Asked for, not as one types: the proofs run. Of this revision only, and
  // forgotten when the project changes (see `useNews`).
  const { data, error, isFetching, refetch } = useQuery({
    queryKey: ["release", base.trim()],
    queryFn: ({ signal }) =>
      ask<Report>(`/release?base=${encodeURIComponent(base.trim())}`, {
        signal,
      }),
    enabled: false,
    retry: false,
  });
  return (
    <section className="grid gap-3">
      <div>
        <h2 className="font-semibold">Before a release</h2>
        <p className="text-sm text-muted-foreground">
          Compare with the Git revision that is out, and run every test and
          proof.
        </p>
      </div>
      <form
        className="flex max-w-md gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          setChecked(base);
          refetch();
        }}
      >
        <Input
          aria-label="Tag, branch or commit"
          value={base}
          onChange={(e) => setBase(e.target.value)}
        />
        <Button type="submit" disabled={isFetching || !base.trim()}>
          {isFetching ? "Checking…" : "Check"}
        </Button>
      </form>
      {error ? (
        <Failure error={error} />
      ) : data ? (
        <Found report={data} />
      ) : checked === base && !isFetching ? (
        <output className="flex items-center gap-2 text-sm">
          <StatusIcon status="wait" />
          The project changed. Check again.
        </output>
      ) : null}
    </section>
  );
}

function Found({ report: r }: { report: Report }) {
  const access = r.access.map((f) => `${f.model} ${f.property}: ${f.message}`);
  const tables = r.tables.flatMap((t) => [
    ...t.migrations.map((m) => `${t.dialect}: ${m} is new`),
    ...t.changes,
  ]);
  return (
    <div className="grid gap-4 rounded-lg border bg-card p-4 text-sm">
      <p className="flex items-center gap-2 font-medium">
        <StatusIcon status={r.ready ? "good" : "bad"} />
        {r.ready ? "Ready to go out" : "Not ready"}
        {r.on ? ` on ${r.on === "sqlite" ? "SQLite" : "PostgreSQL"}` : ""}
        {r.base ? (
          <code className="font-normal text-muted-foreground">
            since {r.base.slice(0, 12)}
          </code>
        ) : null}
      </p>
      <Lines title="In the way" status="bad" lines={r.blocked} />
      <Lines
        title={r.approved ? "A person agreed to" : "For a person to agree to"}
        status={r.approved ? "good" : "wait"}
        lines={r.review.map((h) => h.text)}
      />
      {r.review.length && !r.approved ? (
        <p className="text-muted-foreground">
          To agree, run{" "}
          <code>atom release --base {r.base?.slice(0, 12)} --approve</code> and
          commit <code>access.approved.toml</code>.
        </p>
      ) : null}
      <Lines title="Who gained and who lost" status="quiet" lines={access} />
      <Lines title="Tables" status="quiet" lines={tables} />
      <Lines
        title="Operations with new code"
        status="quiet"
        lines={r.operations}
      />
      <Lines title="Settings" status="quiet" lines={r.settings} />
      <Lines
        title="The app's API"
        status="quiet"
        lines={r.contract.map((c) =>
          c.breaks ? `${c.text}: may break a client` : c.text,
        )}
      />
      <Lines
        title="Holds"
        status="good"
        lines={r.checks
          .filter((c) => c.passed)
          .map((c) => `${c.name}: ${c.message}`)}
      />
      <Lines title="Not run" status="none" lines={r.not_run} />
    </div>
  );
}

function Lines({
  title,
  status,
  lines,
}: {
  title: string;
  status: Status;
  lines: string[];
}) {
  if (!lines.length) return null;
  return (
    <div className="grid gap-1">
      <h3 className="font-medium">{title}</h3>
      <ul className="grid gap-1">
        {lines.map((line) => (
          <li key={line} className="flex items-start gap-2">
            <StatusIcon status={status} className="mt-0.5" />
            <span className="min-w-0 whitespace-pre-wrap break-words">
              {line}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}

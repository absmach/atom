import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import { useQuery } from "@tanstack/react-query";
import type * as React from "react";
import { type State, useWork } from "./data";
import { useChange } from "./design/model-edit";
import { ask } from "./server";

type Change = { sql: string; note: string | null; commented: boolean };

type Data = {
  migrations: {
    dir: string;
    files: { name: string; text: string; edited: boolean }[];
    pending: Change[];
    draft: { file: string; changes: Change[]; by_hand: boolean } | null;
  };
  seeds: [{ file: string; only: string | null }, string][];
  seed_errors: string[];
  advice: {
    model: string;
    fields: string[];
    reason: string;
    has: string[] | null;
  }[];
};

function useData() {
  return useQuery({
    queryKey: ["data"],
    queryFn: ({ signal }) => ask<Data>("/data", { signal }),
  });
}

function Page({
  title,
  about,
  error,
  children,
}: {
  title: string;
  about: string;
  error: Error | null;
  children: React.ReactNode;
}) {
  return (
    <div className="grid max-w-4xl gap-4 p-4">
      <header>
        <h1 className="text-xl font-semibold tracking-tight">{title}</h1>
        <p className="text-sm text-muted-foreground">{about}</p>
      </header>
      {error ? (
        <p className="text-sm text-destructive">{error.message}</p>
      ) : null}
      {children}
    </div>
  );
}

/** A file, folded until it is opened. */
function FileText({
  name,
  text,
  open,
  children,
}: {
  name: string;
  text: string;
  open?: boolean;
  children?: React.ReactNode;
}) {
  return (
    <details open={open} className="rounded-lg border">
      <summary className="flex cursor-pointer items-center gap-2 px-3 py-2 font-mono text-sm">
        {name} {children}
      </summary>
      <pre className="max-h-96 overflow-auto border-t bg-muted p-3 font-mono text-xs">
        {text}
      </pre>
    </details>
  );
}

export function Migrations({ state }: { state: State }) {
  const { data, error } = useData();
  const write = useWork(
    () => ask<{ wrote: string | null }>("/migrations", { method: "POST" }),
    ({ wrote }) => (wrote ? `Wrote ${wrote}` : "Nothing has changed"),
  );
  const m = data?.migrations;
  const waits = state.state?.pending ?? [];
  return (
    <Page
      title="Migrations"
      about="What brings a database to the shape of the model. The newest first."
      error={error}
    >
      {m && m.pending.length > 0 ? (
        <section className="grid gap-3 rounded-lg border p-3">
          <div className="flex items-center justify-between gap-3">
            <h2 className="text-sm font-semibold">
              The model changed, and no migration says so
            </h2>
            <Button
              size="sm"
              disabled={write.isPending}
              onClick={() => write.mutate()}
            >
              Write the migration
            </Button>
          </div>
          {m.pending.map((c) => (
            <ChangeText key={c.sql} change={c} />
          ))}
        </section>
      ) : null}
      {m?.files.length === 0 && m.pending.length === 0 ? (
        <p className="text-sm text-muted-foreground">No migrations yet.</p>
      ) : null}
      {m?.files.toReversed().map((f, i) => (
        <FileText key={f.name} name={f.name} text={f.text} open={i === 0}>
          {waits.includes(f.name) ? (
            <Badge variant="secondary">Not applied</Badge>
          ) : null}
          {m.draft?.file === f.name ? (
            <Badge variant="outline">
              {m.draft.by_hand ? "Changed by hand" : "Follows the model"}
            </Badge>
          ) : null}
          {f.edited && m.draft?.file !== f.name ? (
            <Badge variant="outline">Written by hand</Badge>
          ) : null}
        </FileText>
      ))}
    </Page>
  );
}

function ChangeText({ change }: { change: Change }) {
  return (
    <div className="grid gap-1">
      {change.note ? <p className="text-sm">{change.note}</p> : null}
      <pre className="overflow-auto rounded-md bg-muted p-2 font-mono text-xs">
        {change.sql}
      </pre>
      {change.commented ? (
        <p className="text-xs text-muted-foreground">
          It is left commented out, for you to decide.
        </p>
      ) : null}
    </div>
  );
}

export function Seeds({ state }: { state: State }) {
  const { data, error } = useData();
  const waits = state.state?.seeds ?? [];
  return (
    <Page
      title="Seeds"
      about="The rows a new database begins with."
      error={error}
    >
      {data?.seed_errors.map((e) => (
        <p key={e} className="text-sm text-destructive">
          {e}
        </p>
      ))}
      {data?.seeds.length === 0 ? (
        <p className="text-sm text-muted-foreground">
          No seeds yet. Add rows to a table, and they are kept here.
        </p>
      ) : null}
      {data?.seeds.map(([s, text]) => (
        <FileText key={s.file} name={s.file} text={text}>
          {waits.some((w) => s.file.endsWith(w)) ? (
            <Badge variant="secondary">Not loaded</Badge>
          ) : null}
          {s.only ? <Badge variant="outline">{s.only} only</Badge> : null}
        </FileText>
      ))}
    </Page>
  );
}

export function IndexAdvice() {
  const { data, error } = useData();
  const add = useChange("The index is in the model. A migration adds it");
  const plans = useQuery({
    queryKey: ["state", "plans"],
    queryFn: ({ signal }) =>
      ask<{ model: string; lines: string[]; scans: string[] }[]>(
        "/database/plans",
        { signal },
      ),
  });
  const scans = plans.data?.filter((p) => p.scans.length > 0) ?? [];
  return (
    <Page
      title="Index advice"
      about="What the rules compare, and how the database would run each list."
      error={error ?? plans.error}
    >
      {data?.advice.length === 0 ? (
        <p className="text-sm">The rules have every index they need.</p>
      ) : null}
      {data && data.advice.length > 0 ? (
        <ul className="divide-y rounded-lg border text-sm">
          {data.advice.map((a) => (
            <li
              key={`${a.model} ${a.fields}`}
              className="flex items-center justify-between gap-3 px-3 py-2"
            >
              <div className="grid gap-1">
                <code>
                  {a.model} ({a.fields.join(", ")})
                </code>
                <span className="text-muted-foreground">{a.reason}</span>
              </div>
              <Button
                size="sm"
                variant="outline"
                disabled={add.isPending}
                onClick={() =>
                  add.mutate({
                    do: "set_index",
                    model: a.model,
                    fields: a.fields,
                    on: true,
                  })
                }
              >
                Add to the model
              </Button>
            </li>
          ))}
        </ul>
      ) : null}
      {plans.data ? (
        <section className="grid gap-2">
          <h2 className="text-sm font-semibold">
            {scans.length === 0
              ? "Every list query uses an index"
              : `${scans.length} list queries read a whole table`}
          </h2>
          {scans.length > 0 ? (
            <p className="text-sm text-muted-foreground">
              A database reads a small table whole even where there is an index.
            </p>
          ) : null}
          {scans.map((p) => (
            <FileText key={p.model} name={p.model} text={p.lines.join("\n")} />
          ))}
        </section>
      ) : null}
    </Page>
  );
}

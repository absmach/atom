import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  AlertDialogTrigger,
} from "@atom/ui/alert-dialog";
import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import { useQuery } from "@tanstack/react-query";
import type * as React from "react";
import { AskAgent } from "./ask-agent";
import { useChange } from "./design/model-edit";
import { ask } from "./server";
import { type State, useWork } from "./work";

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
  advice: Advice[];
  /** The references that no index finds records by. */
  references: Advice[];
  /** Declared indexes that another one, on `by`, makes needless. */
  covered: { model: string; fields: string[]; by: string[] }[];
  unindexed_names: string[];
};

type Advice = {
  model: string;
  fields: string[];
  reason: string;
  has: string[] | null;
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
    <div className="grid max-w-4xl grid-cols-[minmax(0,1fr)] gap-4 p-4">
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
  tools,
}: {
  name: string;
  text: string;
  open?: boolean;
  children?: React.ReactNode;
  /** What can be done with it. */
  tools?: React.ReactNode;
}) {
  return (
    <details open={open} className="rounded-lg border">
      <summary className="flex cursor-pointer items-center gap-2 px-3 py-2 font-mono text-sm">
        {name} {children}
      </summary>
      <pre className="max-h-96 overflow-auto border-t bg-muted p-3 font-mono text-xs">
        {text}
      </pre>
      {tools ? (
        <div className="flex flex-wrap gap-2 border-t p-2">{tools}</div>
      ) : null}
    </details>
  );
}

type Difference = {
  code: string;
  error: boolean;
  message: string;
  file: string | null;
};

/** What the migrations make that the model does not say, or the reverse. */
function Differences() {
  const { data } = useQuery({
    queryKey: ["data", "differences"],
    queryFn: ({ signal }) =>
      ask<Difference[] | null>("/migrations/differences", { signal }),
  });
  if (!data?.length) return null;
  return (
    <section className="grid gap-2 rounded-lg border p-3 text-sm">
      <div className="flex items-center justify-between gap-3">
        <h2 className="font-semibold">The migrations differ from the model</h2>
        <AskAgent task={{ task: "drift" }}>Have the agent fix it</AskAgent>
      </div>
      <ul className="grid gap-1">
        {data.map((d) => (
          <li key={`${d.code} ${d.message}`}>
            <span className={d.error ? "text-destructive" : undefined}>
              {d.message}
            </span>{" "}
            <span className="text-xs text-muted-foreground">
              {d.code}, {d.file ?? "in no migration yet"}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

type Work = { do: "finish" | "discard" | "squash"; force: boolean };

function useMigrating() {
  return useWork(
    (work: Work) =>
      ask<{ said: string }>("/migrations", { method: "PUT", body: work }),
    ({ said }) => said,
  );
}

/** Something that cannot be taken back, asked twice. */
function Sure({
  label,
  title,
  about,
  onSure,
}: {
  label: string;
  title: string;
  about: string;
  onSure: () => void;
}) {
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button size="sm" variant="outline">
          {label}
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{title}</AlertDialogTitle>
          <AlertDialogDescription>{about}</AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction variant="destructive" onClick={onSure}>
            {label}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

export function Migrations({ state }: { state: State }) {
  const { data, error } = useData();
  const change = useMigrating();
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
      <Differences />
      {m && m.files.length > 1 ? (
        <div>
          {m.files.some((f) => f.edited) ? (
            <AskAgent task={{ task: "squash" }}>
              Have the agent squash them
            </AskAgent>
          ) : (
            <Sure
              label="Squash into one"
              title="Replace every migration with one?"
              about="It makes the tables as the model has them now. A database that has the old migrations must be reset, so do not do this once the app is in use."
              onSure={() => change.mutate({ do: "squash", force: false })}
            />
          )}
        </div>
      ) : null}
      {m?.files.length === 0 && m.pending.length === 0 ? (
        <p className="text-sm text-muted-foreground">No migrations yet.</p>
      ) : null}
      {m?.files.toReversed().map((f, i) => (
        <FileText
          key={f.name}
          name={f.name}
          text={f.text}
          open={i === 0}
          tools={
            <>
              <AskAgent
                task={{
                  task: "review",
                  what: `the migration ${m.dir}/${f.name}`,
                }}
              >
                Have the agent review it
              </AskAgent>
              {m.draft?.file === f.name ? (
                <>
                  <Button
                    size="sm"
                    disabled={change.isPending}
                    title="Later changes of the model go in the next migration"
                    onClick={() =>
                      change.mutate({ do: "finish", force: false })
                    }
                  >
                    Finish it
                  </Button>
                  <Sure
                    label="Discard"
                    title={`Discard ${f.name}?`}
                    about={
                      f.edited
                        ? "It has SQL written by hand, which would be lost. The model keeps its changes."
                        : "The model keeps its changes, which wait for a migration again."
                    }
                    onSure={() =>
                      change.mutate({ do: "discard", force: f.edited })
                    }
                  />
                </>
              ) : null}
            </>
          }
        >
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
      <div>
        <AskAgent task={{ task: "seed" }}>
          Have the agent write sample data
        </AskAgent>
      </div>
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

/** Indexes of the models, each with what is said of it and what to do. */
function Indexes<T extends { model: string; fields: string[] }>({
  of,
  says,
  action,
  disabled,
  onAct,
}: {
  of: T[];
  says: (index: T) => string;
  action: string;
  disabled: boolean;
  onAct: (index: { model: string; fields: string[] }) => void;
}) {
  return (
    <ul className="divide-y rounded-lg border text-sm">
      {of.map((x) => (
        <li
          key={`${x.model} ${x.fields}`}
          className="flex items-center justify-between gap-3 px-3 py-2"
        >
          <div className="grid gap-1">
            <code>
              {x.model} ({x.fields.join(", ")})
            </code>
            <span className="text-muted-foreground">{says(x)}</span>
          </div>
          <Button
            size="sm"
            variant="outline"
            disabled={disabled}
            onClick={() => onAct({ model: x.model, fields: x.fields })}
          >
            {action}
          </Button>
        </li>
      ))}
    </ul>
  );
}

export function IndexAdvice() {
  const { data, error } = useData();
  const add = useChange("The index is in the model. A migration adds it");
  const remove = useChange("The index left the model. A migration drops it");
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
        <Indexes
          of={data.advice}
          says={(a) => a.reason}
          action="Add to the model"
          disabled={add.isPending}
          onAct={(index) => add.mutate({ do: "set_index", ...index, on: true })}
        />
      ) : null}
      {data && data.references.length > 0 ? (
        <section className="grid gap-2">
          <h2 className="text-sm font-semibold">References without an index</h2>
          <p className="text-sm text-muted-foreground">
            Worth one where there will be many records. Each index makes writes
            slower.
          </p>
          <Indexes
            of={data.references}
            says={(a) => a.reason}
            action="Add to the model"
            disabled={add.isPending}
            onAct={(index) =>
              add.mutate({ do: "set_index", ...index, on: true })
            }
          />
        </section>
      ) : null}
      {data && data.covered.length > 0 ? (
        <section className="grid gap-2">
          <h2 className="text-sm font-semibold">Indexes that can go</h2>
          <Indexes
            of={data.covered}
            says={(c) => `The index on ${c.by.join(", ")} does the same.`}
            action="Remove from the model"
            disabled={remove.isPending}
            onAct={(index) =>
              remove.mutate({ do: "set_index", ...index, on: false })
            }
          />
        </section>
      ) : null}
      {data && data.unindexed_names.length > 0 ? (
        <section className="grid gap-2">
          <h2 className="text-sm font-semibold">Names searched one by one</h2>
          <p className="text-sm text-muted-foreground">
            A search looks through the names of{" "}
            {data.unindexed_names.join(", ")}. PostgreSQL reads every record for
            it, even where other fields have an index. Where there will be many,
            write <code>@search name: String</code> in the entity, and a
            migration adds the index.
          </p>
        </section>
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
          {scans.length > 0 ? (
            <div>
              <AskAgent task={{ task: "indexes" }}>
                Have the agent add indexes
              </AskAgent>
            </div>
          ) : null}
          {scans.map((p) => (
            <FileText key={p.model} name={p.model} text={p.lines.join("\n")} />
          ))}
        </section>
      ) : null}
    </Page>
  );
}

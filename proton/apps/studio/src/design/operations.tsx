import { Button } from "@atom/ui/button";
import { FileCode, Play } from "lucide-react";
import * as React from "react";
import { Failure, useRules } from "../access-rules";
import { useEmbedded } from "../embedded";
import type { Goal } from "./source";
import { Try } from "./try-operation";

type One =
  | { type: "Long" | "String" | "Bool" }
  | { type: "Enum"; name: string; values: string[] }
  | { type: "Record"; model: string };
type Takes = One & { optional?: boolean };

type Script = { file: string; export: string };

/** What code may use that is not of Atom. */
type Outside = { hosts: string[]; secrets: string[] };

/** One of the app's own operations, or functions. */
export type Operation = {
  /** `Item.reserve` */
  name: string;
  model: string;
  input: Record<string, Takes>;
  result: One | { type: "Fields"; fields: Record<string, Takes> };
  handler: { script: Script } | { native: string };
  /** What a function has, which calls other services. */
  outside?: Outside;
  who: [role: string, when: string | null][];
  /** The tables of the records in `result`, by their models. */
  tables: Record<string, string>;
  /** What the rules allow only while it runs. */
  opens: Opened[];
  /** The jobs that run it. */
  jobs: Job[];
};

/** When a job starts, and as which platform role it runs or is taken. */
type Job = { name: string; on: string; role: string; when: string };

type Opened = {
  model: string;
  /** `create`, or for one field `update .stock`. */
  target: string;
  roles: string[];
  when: string | null;
  /** The fields it leaves out: they have rules of their own. */
  except: string[];
};

/** Code that another service calls. */
type Hook = Outside & {
  name: string;
  role: string;
  handler: { script: Script };
};

type Setting = { name: string; type: string; default?: unknown };

/** What of the app is code, as proton.toml declares it. */
export type Code = { operations: Operation[]; hooks: Hook[] };

export const useOperations = () =>
  useRules<Code & { settings: Setting[]; jobs: Job[] }>("operations");

const called = (t: One) =>
  t.type === "Enum" ? t.name : t.type === "Record" ? t.model : t.type;

const listed = (all: [string, Takes][]) =>
  all.map(([k, t]) => `${k}${t.optional ? "?" : ""}: ${called(t)}`).join(", ");

/** `create Reservation`, or a field: `update stock of Item`. */
function opened({ model, target, except }: Opened) {
  const [action, field] = target.split(" .");
  if (field) return `${action} ${field} of ${model}`;
  const but = except.length > 0 ? `, but not its ${except.join(", ")}` : "";
  return `${action} ${model}${but}`;
}

/** What the app's own code does, for whom, and a way to try it. */
export function Operations({ onOpen }: { onOpen: (goal: Goal) => void }) {
  const { data, error } = useOperations();
  if (error)
    return (
      <div className="p-5">
        <Failure error={error} />
      </div>
    );
  if (!data) return null;
  return (
    <div className="grid w-full max-w-4xl content-start gap-4 overflow-y-auto p-5 text-sm">
      <header className="grid gap-1">
        <h1 className="text-xl font-semibold tracking-tight">Operations</h1>
        <p className="text-muted-foreground">
          Steps of the app that run your own code. An operation is done whole or
          not at all, and a function calls other services.
        </p>
      </header>
      {data.operations.length === 0 ? (
        <p>
          None yet, and most apps need none: people read and write records under
          the rules. For a step that reads and then decides, such as taking from
          a stock, ask your agent for an operation.
        </p>
      ) : null}
      {data.operations.map((of) => (
        <One key={of.name} of={of} onOpen={onOpen} />
      ))}
      {data.hooks.map((of) => (
        <section
          key={of.name}
          aria-label={`Hook ${of.name}`}
          className="grid gap-3 rounded-xl border bg-card p-4 shadow-card"
        >
          <header className="flex flex-wrap items-center gap-2">
            <h2 className="grow font-semibold">
              {of.name} <Kind>hook</Kind>
            </h2>
            <Open script={of.handler.script} onOpen={onOpen} />
          </header>
          <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5">
            <dt className="text-muted-foreground">Called at</dt>
            <dd>
              <code>POST /app/hooks/{of.name}</code>
              <span className="text-muted-foreground">
                {" "}
                by anybody: its code checks who it is
              </span>
            </dd>
            <dt className="text-muted-foreground">Runs as</dt>
            <dd>{of.role}</dd>
            <Reaches {...of} />
          </dl>
        </section>
      ))}
      {data.jobs.length > 0 ? (
        <section className="grid gap-1.5" aria-label="Jobs for your server">
          <h2 className="font-semibold">Jobs for your own server</h2>
          {data.jobs.map((job) => (
            <p key={job.name}>
              <code>{job.name}</code> on {job.on}, {job.when}{" "}
              <span className="text-muted-foreground">
                for who holds the role {job.role}
              </span>
            </p>
          ))}
        </section>
      ) : null}
      {data.settings.length > 0 ? (
        <section className="grid gap-1.5" aria-label="Settings">
          <h2 className="font-semibold">Settings of the code</h2>
          {data.settings.map((s) => (
            <p key={s.name}>
              <code>{s.name}</code>{" "}
              <span className="text-muted-foreground">
                {s.type},{" "}
                {s.default === undefined || s.default === null
                  ? "has to be set"
                  : `${s.default} unless it is set`}
              </span>
            </p>
          ))}
        </section>
      ) : null}
    </div>
  );
}

const Kind = ({ children }: { children: string }) => (
  <span className="text-xs font-normal text-muted-foreground">{children}</span>
);

const Open = ({
  script,
  onOpen,
}: {
  script: Script;
  onOpen: (goal: Goal) => void;
}) => (
  <Button
    size="sm"
    variant="ghost"
    onClick={() =>
      onOpen({ file: script.file, path: `export ${script.export}` })
    }
  >
    <FileCode /> {script.file}
  </Button>
);

/** Where the code sends requests, and the secrets it has for that. */
const Reaches = ({ hosts, secrets }: Outside) => (
  <>
    <dt className="text-muted-foreground">Sends to</dt>
    <dd>{hosts.join(", ") || "no other service"}</dd>
    {secrets.length > 0 ? (
      <>
        <dt className="text-muted-foreground">Secrets</dt>
        <dd>
          <code>{secrets.join(", ")}</code>
        </dd>
      </>
    ) : null}
  </>
);

function One({ of, onOpen }: { of: Operation; onOpen: (goal: Goal) => void }) {
  const embedded = useEmbedded();
  const [trying, setTrying] = React.useState(false);
  const code = "script" in of.handler ? of.handler.script : null;
  const input = Object.entries(of.input);
  return (
    <section
      aria-label={of.name}
      className="grid gap-3 rounded-xl border bg-card p-4 shadow-card"
    >
      <header className="flex flex-wrap items-center gap-2">
        <h2 className="grow font-semibold">
          {of.name} {of.outside ? <Kind>function</Kind> : null}
        </h2>
        {code ? (
          <Open script={code} onOpen={onOpen} />
        ) : (
          <span className="text-muted-foreground">
            In Rust, in the program that runs Atom
          </span>
        )}
        {embedded ? null : (
          <Button
            size="sm"
            variant="outline"
            aria-expanded={trying}
            onClick={() => setTrying(!trying)}
          >
            <Play /> Try it
          </Button>
        )}
      </header>
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5">
        <dt className="text-muted-foreground">Takes</dt>
        <dd>{listed(input) || "nothing"}</dd>
        <dt className="text-muted-foreground">Gives</dt>
        <dd>
          {of.result.type === "Fields"
            ? listed(Object.entries(of.result.fields))
            : called(of.result)}
        </dd>
        <dt className="text-muted-foreground">For</dt>
        <dd>
          {of.who.length > 0
            ? null
            : of.jobs.length > 0
              ? "nobody: Atom runs it"
              : "nobody: no rule allows it to a person"}
          {of.who.map(([role, when]) => (
            <p key={`${role} ${when}`}>
              {role}
              {when ? (
                <span className="text-muted-foreground"> where {when}</span>
              ) : null}
            </p>
          ))}
        </dd>
        {of.outside ? <Reaches {...of.outside} /> : null}
        {of.jobs.length > 0 ? (
          <>
            <dt className="text-muted-foreground">Runs by itself</dt>
            <dd>
              {of.jobs.map((job) => (
                <p key={job.name}>
                  {job.when}
                  <span className="text-muted-foreground">
                    {" "}
                    as {job.role}, job {job.name}
                  </span>
                </p>
              ))}
            </dd>
          </>
        ) : null}
        {of.opens.length > 0 ? (
          <>
            <dt className="text-muted-foreground">Only while it runs</dt>
            <dd>
              {of.opens.map((o) => (
                <p key={`${opened(o)} ${o.roles} ${o.when}`}>
                  {opened(o)}
                  <span className="text-muted-foreground">
                    {" "}
                    for {o.roles.join(", ")}
                    {o.when ? ` where ${o.when}` : null}
                  </span>
                </p>
              ))}
            </dd>
          </>
        ) : null}
      </dl>
      {trying ? <Try of={of} /> : null}
    </section>
  );
}

import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import { Input } from "@atom/ui/input";
import { useQuery } from "@tanstack/react-query";
import { ExternalLink, Play, Square } from "lucide-react";
import * as React from "react";
import { Reset } from "./data";
import type { Project } from "./project";
import { Log } from "./run-log";
import { ask } from "./server";
import { DATABASES, useWork } from "./work";

type Person = {
  identifier: string;
  name: string;
  tenants: { id: string; name: string; roles: string[] }[];
};

/** `"starting"`, or one of these with an address or a reason. */
type Said = string | { [state: string]: string } | null;

export type Run = {
  on: boolean;
  /** Some version of the app answers. */
  up: boolean;
  /** The password of everyone made by the seeds. */
  password: string;
  /** Where each of the people signs in. */
  links: { app: string | null; console: string | null }[];
  heard: {
    state: Said;
    console: Said;
    web: Said;
    /** The UI is shown as it is built for production, not live. */
    built: boolean;
    people: Person[];
    seen: {
      people: [string, [string, number][]][];
      errors: string[];
      unseen: string[];
    } | null;
    database: string;
    old_seeds: boolean;
    log: string[];
  };
};

export const said = (what: Said, state: string) =>
  what && typeof what === "object" ? what[state] : undefined;

/** Whether the app runs, and what it said. */
export function useRun() {
  return useQuery({
    queryKey: ["run"],
    queryFn: ({ signal }) => ask<Run>("/run", { signal }),
  });
}

export function useStart() {
  return useWork(
    () => ask("/run", { body: {} }),
    () => "The app is starting",
  );
}

export function RunTab({ project }: { project: Project }) {
  const { data, error } = useRun();
  const start = useStart();
  const stop = useWork(
    () => ask("/run", { method: "DELETE" }),
    () => "The app has stopped",
  );
  if (error) {
    return <p className="p-6 text-sm text-destructive">{error.message}</p>;
  }
  if (!data) return null;
  const { heard, on, up } = data;
  const failed = said(heard.state, "failed");
  const kept = said(heard.state, "kept");
  const at = said(heard.state, "running");
  const title = failed
    ? "Not running"
    : kept
      ? "Running the last version that works"
      : at
        ? "Running"
        : on
          ? "Starting…"
          : "Not running";
  const about =
    failed ??
    kept ??
    (at
      ? `Atom at ${at} on ${heard.database}. Save a change and it starts again with it.`
      : on
        ? null
        : `Run Atom on this project and its database (${DATABASES[project.database]}), and sign in as anyone there.`);

  return (
    <div className="mx-auto grid max-w-4xl gap-6 p-6">
      <header className="flex flex-wrap items-start gap-3">
        <div className="min-w-0 grow basis-0">
          <h1 className="text-xl font-semibold tracking-tight">{title}</h1>
          {about ? (
            <p
              className={
                failed || kept
                  ? "mt-1 font-mono text-sm whitespace-pre-wrap text-destructive"
                  : "mt-1 text-sm text-muted-foreground"
              }
            >
              {about}
            </p>
          ) : null}
        </div>
        {on ? (
          <>
            <Reset />
            <Button
              size="sm"
              variant="outline"
              disabled={stop.isPending}
              onClick={() => stop.mutate()}
            >
              <Square /> {stop.isPending ? "Stopping…" : "Stop"}
            </Button>
          </>
        ) : (
          <Button
            disabled={start.isPending || project.schema === null}
            onClick={() => start.mutate()}
          >
            <Play /> Run the app
          </Button>
        )}
      </header>
      {on && heard.old_seeds ? (
        <Alert>
          <AlertTitle>The seeds changed</AlertTitle>
          <AlertDescription>
            This database was built with other seeds. Reset and reseed to see
            the new ones.
          </AlertDescription>
        </Alert>
      ) : null}
      {up ? <WebApp heard={heard} /> : null}
      {on || heard.log.length > 0 ? (
        // Open by itself while it starts or after it failed.
        <Log lines={heard.log} open={!!failed || !!kept || (on && !at)} />
      ) : null}
      {up ? <People run={data} /> : null}
    </div>
  );
}

function WebApp({ heard: { web, built, seen } }: { heard: Run["heard"] }) {
  const show = useWork((built: boolean) => ask("/run/ui", { body: { built } }));
  const url = said(web, "ready");
  const missing = said(web, "missing");
  return (
    <>
      {web !== "none" ? (
        <section className="flex items-center justify-between gap-3 rounded-lg border bg-card p-4 text-sm">
          <div>
            <h2 className="font-semibold">The app's UI</h2>
            <p className="text-muted-foreground">
              {url ??
                (missing
                  ? `Not running: ${missing}`
                  : built
                    ? "Building…"
                    : "Starting… The first time, its packages are installed too.")}
            </p>
            <p className="text-muted-foreground">
              {built
                ? "As it is built for production. It does not follow your changes."
                : "Live: it follows each change to the files of ui/."}
            </p>
          </div>
          <div className="flex shrink-0 gap-2">
            {built ? (
              <Button
                variant="ghost"
                disabled={show.isPending}
                onClick={() => show.mutate(false)}
              >
                Show it live
              </Button>
            ) : null}
            <Button
              variant="outline"
              disabled={show.isPending || web === "starting"}
              title="Build the UI as for production, and show that"
              onClick={() => show.mutate(true)}
            >
              {built ? "Build again" : "Build"}
            </Button>
            <Open href={url}>Open the app</Open>
          </div>
        </section>
      ) : null}
      {seen && (seen.errors.length > 0 || seen.unseen.length > 0) ? (
        <Alert variant="destructive">
          <AlertTitle>The seeds, seen through the app's API</AlertTitle>
          <AlertDescription>
            {seen.errors.map((e) => (
              <p key={e}>{e}</p>
            ))}
            {seen.unseen.length > 0 ? (
              <p>Nobody sees any {seen.unseen.join(", ")}.</p>
            ) : null}
          </AlertDescription>
        </Alert>
      ) : null}
    </>
  );
}

/** How many people are listed before a search is offered and the rest wait. */
const FEW = 8;

function People({ run }: { run: Run }) {
  const { console, people } = run.heard;
  const at = said(console, "ready");
  const [find, setFind] = React.useState("");
  const [all, setAll] = React.useState(false);
  const want = find.trim().toLowerCase();
  const found = people
    .map((p, i) => ({ p, links: run.links[i] }))
    .filter(({ p }) =>
      [p.name, p.identifier, ...p.tenants.flatMap((t) => [t.name, ...t.roles])]
        .join(" ")
        .toLowerCase()
        .includes(want),
    );
  const shown = all || want ? found : found.slice(0, FEW);
  return (
    <section className="grid gap-2">
      <div className="flex items-center gap-3">
        <h2 className="grow text-sm font-semibold">
          Sign in as{" "}
          <span className="font-normal text-muted-foreground">
            {people.length}
          </span>
        </h2>
        {people.length > FEW ? (
          <Input
            aria-label="Find someone"
            placeholder="Find by name, tenant or role"
            value={find}
            onChange={(e) => setFind(e.target.value)}
            className="h-8 w-64"
          />
        ) : null}
      </div>
      <p className="text-sm text-muted-foreground">
        {at
          ? `Opens in your browser. Everyone's password here is ${run.password}.`
          : "The console is starting."}
      </p>
      <ul className="divide-y rounded-lg border bg-card text-sm">
        {shown.map(({ p, links }) => (
          <li key={p.identifier} className="flex items-center gap-3 px-4 py-2">
            <div className="min-w-0 grow">
              <span className="font-medium">{p.name}</span>{" "}
              {p.identifier === p.name ? null : (
                <span className="text-muted-foreground">{p.identifier}</span>
              )}
              <div className="flex flex-wrap gap-1">
                {p.tenants.map((t) => (
                  <Badge key={t.id} variant="secondary">
                    {[t.name, t.roles.join(", ")].filter(Boolean).join(": ")}
                  </Badge>
                ))}
              </div>
            </div>
            <Open href={links?.app}>App</Open>
            <Open href={links?.console}>Console</Open>
          </li>
        ))}
        {shown.length === 0 ? (
          <li className="px-4 py-3 text-muted-foreground">
            Nobody here is like that.
          </li>
        ) : null}
      </ul>
      {shown.length < found.length ? (
        <Button
          size="sm"
          variant="ghost"
          className="justify-self-start"
          onClick={() => setAll(true)}
        >
          Show all {found.length}
        </Button>
      ) : null}
    </section>
  );
}

function Open({
  href,
  children,
}: {
  href: string | null | undefined;
  children: React.ReactNode;
}) {
  if (!href) return null;
  return (
    <Button size="sm" variant="outline" asChild>
      <a href={href} target="_blank" rel="noreferrer">
        {children} <ExternalLink />
      </a>
    </Button>
  );
}

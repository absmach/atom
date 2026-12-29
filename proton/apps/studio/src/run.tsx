import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import { Input } from "@atom/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@atom/ui/tabs";
import { ExternalLink, Play, Square } from "lucide-react";
import * as React from "react";
import { Reset } from "./data";
import type { Project } from "./project";
import { count, type Kept, LOOK, Log, useLog } from "./run-log";
import { type Run, said, useRun, useStart, useStop } from "./running";
import { ask } from "./server";
import { Services } from "./services";
import { useViewAs } from "./view-as";
import { DATABASES, useWork } from "./work";

/** How the app runs, who it can be tried as, and what it says meanwhile. */
export function RunTab({ project }: { project: Project }) {
  const { data, error } = useRun();
  const log = useLog();
  const start = useStart();
  const stop = useStop();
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
    <div className="mx-auto grid max-w-6xl gap-6 p-6">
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
              variant="destructive"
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
      {on ? <Services heard={heard} /> : null}
      {up || (log && (on || log.lines.length > 0)) ? (
        <Below run={data} log={log} />
      ) : null}
    </div>
  );
}

/** Who the app can be tried as, and what it says. Until it is up there is
 * nobody to try it as, and its log says why. */
function Below({ run, log }: { run: Run; log: Kept | undefined }) {
  const [tab, setTab] = React.useState("users");
  // Kept here, as a tab goes while the other is open.
  const [look, setLook] = React.useState(LOOK);
  const [sought, setSought] = React.useState(NOBODY);
  const errors = log ? count(log.lines, "error") : 0;
  return (
    <Tabs value={run.up ? tab : "logs"} onValueChange={setTab}>
      <TabsList variant="line">
        <TabsTrigger value="users" disabled={!run.up}>
          Users
          {run.up ? (
            <span className="font-normal text-muted-foreground">
              {run.heard.people.length}
            </span>
          ) : null}
        </TabsTrigger>
        <TabsTrigger value="logs">
          Logs
          {errors ? (
            <span className="font-normal text-destructive">
              {errors} {errors === 1 ? "error" : "errors"}
            </span>
          ) : null}
        </TabsTrigger>
      </TabsList>
      <TabsContent value="users" className="pt-2">
        <People
          run={run}
          sought={sought}
          onSeek={(to) => setSought((was) => ({ ...was, ...to }))}
        />
      </TabsContent>
      <TabsContent value="logs" className="pt-2">
        {log ? (
          <Log
            kept={log}
            look={look}
            onLook={(to) => setLook((was) => ({ ...was, ...to }))}
          />
        ) : null}
      </TabsContent>
    </Tabs>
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
          <AlertTitle>What the users see of the seeds</AlertTitle>
          <AlertDescription>
            {seen.errors.map((e) => (
              <p key={e}>{e}</p>
            ))}
            {seen.unseen.length > 0 ? (
              <p>
                The database has records of {seen.unseen.join(", ")}, but none
                of the users tried sees any. The access rules or the seeds may
                be missing something, or only someone else sees them: six users
                are tried at most, each with other roles in their first tenant.
              </p>
            ) : null}
          </AlertDescription>
        </Alert>
      ) : null}
    </>
  );
}

/** How many people are listed before a search is offered and the rest wait. */
const FEW = 8;

/** Who is looked for among them, and whether all are listed. */
type Sought = { find: string; all: boolean };
const NOBODY: Sought = { find: "", all: false };

function People({
  run,
  sought: { find, all },
  onSeek,
}: {
  run: Run;
  sought: Sought;
  onSeek: (change: Partial<Sought>) => void;
}) {
  const { console, people } = run.heard;
  const at = said(console, "ready");
  const [last, setLast] = useViewAs();
  const want = find.trim().toLowerCase();
  const found = people
    .map((p, i) => ({ p, links: run.links[i] }))
    // Who the app was last seen as comes first.
    .sort(
      (a, b) =>
        Number(b.p.identifier === last) - Number(a.p.identifier === last),
    )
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
        <p className="grow text-sm text-muted-foreground">
          {at
            ? `View the app as any of them, in your browser. Everyone's password here is ${run.password}.`
            : "The console is starting."}
        </p>
        {/* Also while few are left after a restart, or it could not be cleared. */}
        {people.length > FEW || find ? (
          <Input
            aria-label="Find someone"
            placeholder="Find by name, tenant or role"
            value={find}
            onChange={(e) => onSeek({ find: e.target.value })}
            className="h-8 w-52"
          />
        ) : null}
      </div>
      <ul className="divide-y rounded-lg border bg-card text-sm">
        {shown.map(({ p, links }) => (
          <li key={p.identifier} className="flex items-center gap-2 px-4 py-2">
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
            <Open
              href={links?.app}
              title={`Open the app as ${p.name}`}
              onOpen={() => setLast(p.identifier)}
            >
              App
            </Open>
            <Open
              quiet
              href={links?.console}
              title={`Open Atom's console as ${p.name}`}
              onOpen={() => setLast(p.identifier)}
            >
              Console
            </Open>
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
          onClick={() => onSeek({ all: true })}
        >
          Show all {found.length}
        </Button>
      ) : null}
    </section>
  );
}

function Open({
  href,
  title,
  quiet,
  onOpen,
  children,
}: {
  href: string | null | undefined;
  title?: string;
  quiet?: boolean;
  onOpen?: () => void;
  children: React.ReactNode;
}) {
  if (!href) return null;
  return (
    <Button size="sm" variant={quiet ? "ghost" : "outline"} asChild>
      <a
        href={href}
        target="_blank"
        rel="noreferrer"
        title={title}
        onClick={onOpen}
      >
        {children} <ExternalLink />
      </a>
    </Button>
  );
}

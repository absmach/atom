import { DatabasePage } from "@atom/database";
import {
  type DatabaseContextValue,
  DatabaseProvider,
  databaseOver,
} from "@atom/database/client";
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
import { Button } from "@atom/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@atom/ui/dropdown-menu";
import { Input } from "@atom/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@atom/ui/popover";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { useQuery } from "@tanstack/react-query";
import { Copy, ListPlus, RotateCcw, Sparkles } from "lucide-react";
import * as React from "react";
import { useAgents } from "./agent-context";
import { copy } from "./copy";
import { IndexAdvice, Migrations, Seeds } from "./data-pages";
import { forgetCalls, placeOf } from "./design/calls";
import { useEmbedded } from "./embedded";
import { type Project, useProject } from "./project";
import { ask, send } from "./server";
import { useView } from "./views";
import { DATABASES, type State, useDatabaseState, useWork } from "./work";

const PAGES: Record<string, React.ComponentType<{ state: State }>> = {
  migrations: Migrations,
  seeds: Seeds,
  advice: IndexAdvice,
};

/** The pages about the project's own database, once there is one. */
export function ProjectDatabase({
  project,
  children,
}: {
  project: Project;
  children: (state: State) => React.ReactNode;
}) {
  const { data, error } = useDatabaseState();
  const embedded = useEmbedded();
  const value = React.useMemo<DatabaseContextValue>(
    () => ({
      client: databaseOver(project.database, (path, init) =>
        send(`/database${path}`, init),
      ),
      path: "/data",
      accessPath: "/access?view=ask",
      tenant: null,
    }),
    [project.database],
  );
  if (error) {
    return <p className="p-6 text-sm text-destructive">{error.message}</p>;
  }
  if (!data) return null;
  if (!data.state)
    return embedded ? (
      <p className="p-6 text-sm text-muted-foreground">There is no data yet.</p>
    ) : (
      <NoDatabase state={data} />
    );
  return <DatabaseProvider value={value}>{children(data)}</DatabaseProvider>;
}

export function DataTab({ project }: { project: Project }) {
  return (
    <ProjectDatabase project={project}>
      {(state) => <Data state={state} />}
    </ProjectDatabase>
  );
}

function Data({ state }: { state: State }) {
  const embedded = useEmbedded();
  const Page = PAGES[useView() ?? ""];
  // Its tables come and go with the program it is part of.
  if (embedded) return <DatabasePage className="h-full" />;
  return (
    <div className="flex h-full flex-col">
      {Page || lacks(state) ? <StateBar state={state} /> : null}
      {Page ? (
        <div className="min-h-0 grow overflow-y-auto">
          <Page state={state} />
        </div>
      ) : (
        <DatabasePage
          className="min-h-0 grow"
          tools={(t) =>
            t.app ? (
              <>
                <AboutTable table={t.name} />
                <AddRows table={t.name} />
              </>
            ) : null
          }
        />
      )}
    </div>
  );
}

/** What stands between the database and the project's files, if anything. */
function lacks({ state }: State) {
  if (!state) return null;
  if (state.stuck) return state.stuck;
  if (state.pending.length > 0)
    return `${state.pending.join(", ")} not applied yet`;
  if (state.seeds.length > 0) return `${state.seeds.join(", ")} not loaded yet`;
  return state.old_seeds
    ? "Seed files changed since they were loaded. Reset to see them."
    : null;
}

/** Which database it is, and the one click that brings it up to date. */
function StateBar({ state: all }: { state: State }) {
  const { about, address, state, dialect } = all;
  const apply = useWork(
    () => ask("/database/apply", { method: "POST" }),
    () => "The database has every migration",
  );
  const seed = useWork(
    () => ask("/database/seed", { method: "POST" }),
    () => "The seeds are loaded",
  );
  if (!state) return null;
  return (
    <div className="flex flex-wrap items-center gap-2 border-b bg-card px-3 py-1.5 text-sm">
      <DatabaseKind dialect={dialect} />
      <span className="text-muted-foreground">{about}</span>
      {address ? (
        <Button
          size="icon-xs"
          variant="ghost"
          aria-label="Copy the address, for another program"
          title="Copy the address, for another program"
          onClick={() => copy(address)}
        >
          <Copy />
        </Button>
      ) : null}
      <span className={state.stuck ? "text-destructive" : undefined}>
        · {lacks(all) ?? "Up to date"}
      </span>
      <span className="ml-auto flex gap-2">
        {!state.stuck && state.pending.length > 0 ? (
          <Button
            size="sm"
            disabled={apply.isPending}
            onClick={() => apply.mutate()}
          >
            Apply migrations
          </Button>
        ) : null}
        {state.pending.length === 0 && state.seeds.length > 0 ? (
          <Button
            size="sm"
            disabled={seed.isPending}
            onClick={() => seed.mutate()}
          >
            Load seeds
          </Button>
        ) : null}
        <Reset />
      </span>
    </div>
  );
}

function DatabaseKind({ dialect }: { dialect: State["dialect"] }) {
  const choose = useWork(
    (database: string) => ask("/kind", { method: "PUT", body: { database } }),
    () => "proton.toml names the other database",
  );
  return (
    <Select value={dialect} onValueChange={(d) => choose.mutate(d)}>
      <SelectTrigger size="sm" aria-label="Kind of database">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {Object.entries(DATABASES).map(([d, label]) => (
          <SelectItem key={d} value={d}>
            {label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

export function Reset() {
  const { data: project } = useProject();
  const reset = useWork(
    () => ask<{ said: string }>("/database/reset", { method: "POST" }),
    ({ said }) => {
      forgetCalls(placeOf(project));
      return said;
    },
  );
  return (
    <AlertDialog>
      <AlertDialogTrigger asChild>
        <Button size="sm" variant="outline" disabled={reset.isPending}>
          <RotateCcw /> {reset.isPending ? "Resetting…" : "Reset and reseed"}
        </Button>
      </AlertDialogTrigger>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Wipe every row?</AlertDialogTitle>
          <AlertDialogDescription>
            The project's database is made anew from the migrations and seeds.
            If one of them fails, the old database stays.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>Cancel</AlertDialogCancel>
          <AlertDialogAction
            variant="destructive"
            onClick={() => reset.mutate()}
          >
            Reset and reseed
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

/** Questions about a table, for the agent. */
function AboutTable({ table }: { table: string }) {
  const { request } = useAgents();
  const { data } = useQuery({
    queryKey: ["questions"],
    queryFn: ({ signal }) => ask<string[]>("/questions", { signal }),
  });
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button size="sm" variant="outline">
          <Sparkles /> Ask
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {data?.map((q, question) => (
          <DropdownMenuItem
            key={q}
            onClick={() => request({ task: "about_table", table, question })}
          >
            {q}
          </DropdownMenuItem>
        ))}
        <DropdownMenuItem
          onClick={() => request({ task: "more_rows", model: table })}
        >
          Add rows like these, as I describe them
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** Made-up rows, kept as a seed file. */
function AddRows({ table }: { table: string }) {
  const [open, setOpen] = React.useState(false);
  const [count, setCount] = React.useState("20");
  const add = useWork(
    () =>
      ask<{ file: string }>("/database/rows", {
        body: { table, count: Number(count) },
      }),
    ({ file }) => `Added, and kept in seeds/${file}`,
  );
  const many = Number(count);
  const fits = Number.isInteger(many) && many > 0 && many <= 10_000;
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button size="sm" variant="outline" disabled={add.isPending}>
          <ListPlus /> {add.isPending ? "Adding…" : "Add rows"}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-64">
        <form
          className="grid gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            if (!fits) return;
            setOpen(false);
            add.mutate();
          }}
        >
          <label htmlFor="more-rows" className="grid gap-1.5 text-sm">
            How many rows
            <Input
              id="more-rows"
              type="number"
              min={1}
              max={10_000}
              value={count}
              onChange={(e) => setCount(e.target.value)}
            />
          </label>
          <p className="text-xs text-muted-foreground">
            They fit the model, and are kept as a seed file, so that a new
            database has them too.
          </p>
          <Button type="submit" size="sm" disabled={!fits}>
            Add
          </Button>
        </form>
      </PopoverContent>
    </Popover>
  );
}

/** SQLite is a file, so Studio makes it unasked. PostgreSQL is a server. */
function NoDatabase({ state }: { state: State }) {
  const make = useWork(
    () => ask<{ filled: string | null }>("/database/open", { method: "POST" }),
    ({ filled }) => filled ?? "The database is open",
  );
  const { dialect, about } = state;
  const { mutate, isIdle } = make;
  React.useEffect(() => {
    if (dialect === "sqlite" && isIdle) mutate();
  }, [dialect, isIdle, mutate]);
  if (dialect === "sqlite" && !make.error)
    return (
      <p className="animate-wait p-6 text-sm text-muted-foreground">
        Making the database, with the sample data…
      </p>
    );
  return (
    <div className="mx-auto grid max-w-md justify-items-start gap-3 p-8">
      <h1 className="text-xl font-semibold">
        This project has no database yet
      </h1>
      <p className="text-sm text-muted-foreground">
        {make.error?.message ??
          `Studio makes one (${about}) with the project's migrations and seeds.`}
      </p>
      <div className="flex gap-2">
        <Button disabled={make.isPending} onClick={() => mutate()}>
          {make.isPending ? "Making it…" : "Make the database"}
        </Button>
        <DatabaseKind dialect={dialect} />
      </div>
    </div>
  );
}

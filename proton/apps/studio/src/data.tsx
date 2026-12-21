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
import { Badge } from "@atom/ui/badge";
import { Button } from "@atom/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@atom/ui/dropdown-menu";
import { Input } from "@atom/ui/input";
import { Link, useNavigation } from "@atom/ui/navigation";
import { Popover, PopoverContent, PopoverTrigger } from "@atom/ui/popover";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@atom/ui/select";
import { useMutation, useQuery } from "@tanstack/react-query";
import {
  Copy,
  Database,
  FileStack,
  Gauge,
  ListPlus,
  RotateCcw,
  Sparkles,
} from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { useAgents } from "./agent-context";
import { copy } from "./copy";
import { IndexAdvice, Migrations, Seeds } from "./data-pages";
import type { Project } from "./project";
import { ask, send } from "./server";

export type State = {
  dialect: Project["database"];
  /** Where the database is, in a few words. */
  about: string;
  /** A connection URL, or a file. */
  address: string | null;
  /** None while there is no database. */
  state: {
    pending: string[];
    stuck: string | null;
    seeds: string[];
    old_seeds: boolean;
  } | null;
};

export const DATABASES = { sqlite: "SQLite", postgres: "PostgreSQL" };

export function useDatabaseState() {
  return useQuery({
    queryKey: ["state"],
    queryFn: ({ signal }) => ask<State>("/database/state", { signal }),
  });
}

/** Something done to the database; the server says what it made old. */
export function useWork<T = unknown, V = void>(
  work: (of: V) => Promise<T>,
  done?: (answer: T) => string,
) {
  return useMutation({
    mutationFn: work,
    onSuccess: (answer) => {
      if (done) toast.success(done(answer));
    },
    onError: (e) => toast.error(e.message),
  });
}

const PAGES = {
  migrations: { label: "Migrations", Icon: FileStack, Page: Migrations },
  seeds: { label: "Seeds", Icon: Database, Page: Seeds },
  advice: { label: "Index advice", Icon: Gauge, Page: IndexAdvice },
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
  const value = React.useMemo<DatabaseContextValue>(
    () => ({
      client: databaseOver(project.database, (path, init) =>
        send(`/database${path}`, init),
      ),
      path: "/data",
      accessPath: "/access",
      tenant: null,
    }),
    [project.database],
  );
  if (error) {
    return <p className="p-6 text-sm text-destructive">{error.message}</p>;
  }
  if (!data) return null;
  if (!data.state) return <NoDatabase state={data} />;
  return <DatabaseProvider value={value}>{children(data)}</DatabaseProvider>;
}

export function DataTab({ project }: { project: Project }) {
  return (
    <ProjectDatabase project={project}>
      {(state) => <Data state={state} />}
    </ProjectDatabase>
  );
}

function Data({ state: data }: { state: State }) {
  const { search } = useNavigation();
  const page = PAGES[search.get("page") as keyof typeof PAGES];
  const waiting = {
    migrations: data.state?.pending.length ?? 0,
    seeds: data.state?.seeds.length ?? 0,
    advice: 0,
  };
  return (
    <div className="flex h-full flex-col">
      <StateBar state={data} />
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
        page={
          page ? (
            <div className="overflow-y-auto">
              <page.Page state={data} />
            </div>
          ) : undefined
        }
        aside={
          <nav aria-label="Review" className="grid gap-0.5 border-t pt-3">
            {Object.entries(PAGES).map(([name, { label, Icon }]) => (
              <Link
                key={name}
                href={`/data?page=${name}`}
                aria-current={
                  PAGES[name as "seeds"] === page ? "page" : undefined
                }
                className="flex items-center gap-2 rounded-md px-2 py-1.5 text-sm hover:bg-muted aria-[current=page]:bg-tint aria-[current=page]:font-medium aria-[current=page]:text-link"
              >
                <Icon className="size-3.5 text-muted-foreground" />
                {label}
                {waiting[name as "seeds"] > 0 ? (
                  <Badge variant="secondary" className="ml-auto">
                    {waiting[name as "seeds"]}
                  </Badge>
                ) : null}
              </Link>
            ))}
          </nav>
        }
      />
    </div>
  );
}

/** What the database lacks, and the one click that brings it up to date. */
function StateBar({
  state: { about, address, state, dialect },
}: {
  state: State;
}) {
  const apply = useWork(
    () => ask("/database/apply", { method: "POST" }),
    () => "The database has every migration",
  );
  const seed = useWork(
    () => ask("/database/seed", { method: "POST" }),
    () => "The seeds are loaded",
  );
  if (!state) return null;
  const say = state.stuck
    ? state.stuck
    : state.pending.length > 0
      ? `${state.pending.join(", ")} not applied yet`
      : state.seeds.length > 0
        ? `${state.seeds.join(", ")} not loaded yet`
        : state.old_seeds
          ? "Seed files changed since they were loaded. Reset to see them."
          : "Up to date";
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
        · {say}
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
  const reset = useWork(
    () => ask<{ said: string }>("/database/reset", { method: "POST" }),
    ({ said }) => said,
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

function NoDatabase({ state }: { state: State }) {
  const make = useWork(
    () => ask<{ filled: string | null }>("/database/open", { method: "POST" }),
    ({ filled }) => filled ?? "The database is open",
  );
  return (
    <div className="mx-auto grid max-w-md justify-items-start gap-3 p-8">
      <h1 className="text-xl font-semibold">
        This project has no database yet
      </h1>
      <p className="text-sm text-muted-foreground">
        Studio makes one ({state.about}) with the project's migrations and
        seeds.
      </p>
      <div className="flex gap-2">
        <Button disabled={make.isPending} onClick={() => make.mutate()}>
          {make.isPending ? "Making it…" : "Make the database"}
        </Button>
        <DatabaseKind dialect={state.dialect} />
      </div>
    </div>
  );
}

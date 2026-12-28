"use client";

import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@atom/ui/alert-dialog";
import { Button } from "@atom/ui/button";
import { Input } from "@atom/ui/input";
import { PaneKeeperContext } from "@atom/ui/pane";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@atom/ui/tabs";
import {
  keepPreviousData,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { ChevronLeft, ChevronRight, Code2, Play, Plus, X } from "lucide-react";
import * as React from "react";
import { toast } from "sonner";
import { useDatabase } from "./client";
import { RecordPanel } from "./record-panel";
import { ResultGrid } from "./result-grid";
import {
  type Answer,
  asCaller,
  type Catalog,
  type DbTable,
  givesRowsOf,
  insertSql,
  namings,
  type Page,
  type Row,
  type SeenAs,
  selectSql,
  shortId,
  type View,
} from "./sql";
import { SqlEditor } from "./sql-editor";
import { ColumnList, IndexList, TriggerList } from "./table-facts";
import { rowCount } from "./table-list";
import { SeenAsBar, ViewAs } from "./view-as";

const PAGE_SIZE = 100;

/** SQL that was run: the `at`th time, from row `offset`. */
type Ran = { at: number; sql: string; offset: number };

export function TableView({
  catalog,
  table,
  only,
  seen,
  onSee,
  tools,
}: {
  catalog: Catalog;
  table: DbTable;
  only: View["only"];
  /** Whose eyes to look through, if not the console's own. */
  seen: SeenAs | null;
  onSee: (seen: SeenAs | null) => void;
  tools?: React.ReactNode;
}) {
  const { dialect, items } = catalog;
  const { client, onChange } = useDatabase();
  const queryClient = useQueryClient();
  const [tab, setTab] = React.useState("rows");
  const [view, setView] = React.useState<View>({ only });
  const [find, setFind] = React.useState("");
  const keeper = React.useContext(PaneKeeperContext);
  const [sql, setSql] = React.useState(() => !!keeper.load("sql").open);
  const [draft, setDraft] = React.useState(() =>
    selectSql(table, { only }, dialect),
  );
  const [ran, setRan] = React.useState<Ran>({ at: 0, sql: draft, offset: 0 });
  const [selected, setSelected] = React.useState<Row | null>(null);
  const [declined, setDeclined] = React.useState(-1);

  const names = React.useMemo(() => namings(items, table), [items, table]);
  const query = useQuery({
    queryKey: ["database-query", client.id, ran, asCaller(seen)],
    queryFn: ({ signal }) =>
      client.request<Answer>("/query", {
        body: {
          sql: ran.sql,
          offset: ran.offset,
          limit: PAGE_SIZE,
          names,
          ...asCaller(seen),
        },
        signal,
      }),
    placeholderData: keepPreviousData,
    retry: false,
    staleTime: Number.POSITIVE_INFINITY,
    refetchOnWindowFocus: false,
  });
  const write = useMutation({
    mutationFn: ({ sql }: Ran) =>
      client.request<Page>("/query", {
        body: { sql, write: true, limit: PAGE_SIZE },
      }),
    onSuccess: ({ changed }) => {
      toast.success(
        changed === null
          ? "Done"
          : `Done: ${changed.toLocaleString("en")} ${changed === 1 ? "row" : "rows"} changed`,
      );
    },
    // It may have made or dropped tables, or changed any count or row that
    // another view shows; not the write itself, which is not read again.
    onSettled: (_, __, wrote) => {
      queryClient.invalidateQueries({ queryKey: ["database"] });
      queryClient.invalidateQueries({ queryKey: ["database-incoming"] });
      queryClient.invalidateQueries({
        queryKey: ["database-query"],
        predicate: (q) => (q.queryKey[2] as Partial<Ran>)?.at !== wrote.at,
      });
    },
  });

  const wrote = write.variables?.at === ran.at;
  const answer = wrote ? write.data : query.data;
  const error = wrote ? write.error : query.error;
  const page = answer && "rows" in answer ? answer : undefined;
  // Rows asked again, as after the rules changed: the open record is the
  // one the new page has, or none when it no longer shows.
  React.useEffect(() => {
    if (!selected || !page || page.rows.includes(selected)) return;
    const id = page.columns.indexOf("id");
    const same = page.rows.find((r) =>
      id >= 0
        ? r[id] === selected[id]
        : JSON.stringify(r) === JSON.stringify(selected),
    );
    setSelected(same ?? null);
  }, [page, selected]);
  // The whole table, only sorted, as the console sees it: its count is the
  // page's total.
  const whole =
    !seen &&
    ran.sql ===
      selectSql(
        table,
        { sort: view.sort?.column ? view.sort : undefined },
        dialect,
      );
  const asks =
    !query.isPlaceholderData &&
    query.data !== undefined &&
    "writes" in query.data &&
    !wrote &&
    declined !== ran.at;
  const busy = query.isFetching || write.isPending;
  const ofTable = !wrote && givesRowsOf(table, ran.sql);

  function run(sql: string, offset = 0) {
    setSelected(null);
    setRan({ at: ran.at + 1, sql, offset });
  }
  function show(next: View) {
    const sql = selectSql(table, next, dialect);
    setView(next);
    setDraft(sql);
    run(sql);
  }
  function edit(sql: string) {
    setTab("rows");
    setSql(true);
    setDraft(sql);
  }

  return (
    <Tabs
      value={tab}
      onValueChange={setTab}
      className="min-h-0 grow gap-0 overflow-hidden"
    >
      <header className="flex flex-wrap items-end gap-x-3 gap-y-2 px-4 pt-4">
        <h1 className="min-w-0 truncate text-xl font-semibold tracking-tight">
          {table.name}
        </h1>
        <span className="pb-0.5 text-sm text-muted-foreground">
          {rowCount(table)} rows ·{" "}
          {dialect === "sqlite" ? "SQLite" : "PostgreSQL"}
        </span>
        <span className="ml-auto flex gap-2">
          <ViewAs catalog={catalog} onView={onSee} />
          {seen ? null : tools}
          {seen ? null : (
            <Button
              size="sm"
              variant="outline"
              onClick={() => edit(insertSql(table))}
            >
              <Plus /> Insert row
            </Button>
          )}
        </span>
      </header>
      <div className="border-b px-4 pt-2">
        <TabsList variant="line">
          <TabsTrigger value="rows">Rows</TabsTrigger>
          <TabsTrigger value="columns">Columns</TabsTrigger>
          <TabsTrigger value="indexes">Indexes</TabsTrigger>
          <TabsTrigger value="triggers">Triggers</TabsTrigger>
        </TabsList>
      </div>

      {seen ? (
        <SeenAsBar seen={seen} table={table} onStop={() => onSee(null)} />
      ) : null}
      <TabsContent value="columns" className="overflow-y-auto p-4">
        <ColumnList table={table} />
      </TabsContent>
      <TabsContent value="indexes" className="overflow-y-auto p-4">
        <IndexList table={table} />
      </TabsContent>
      <TabsContent value="triggers" className="overflow-y-auto p-4">
        <TriggerList table={table} />
      </TabsContent>
      <TabsContent value="rows" className="relative flex min-h-0">
        <div className="flex min-w-0 grow flex-col">
          {/* biome-ignore lint/a11y/noStaticElementInteractions: the editor's
          key, from the controls around it too */}
          <div
            className="grid gap-2 border-b p-3"
            onKeyDown={(e) => {
              // What had the key already, such as the editor, prevents it.
              if (e.key !== "Enter" || !(e.ctrlKey || e.metaKey)) return;
              if (e.defaultPrevented) return;
              e.preventDefault();
              run(draft);
            }}
          >
            {sql ? (
              <SqlEditor
                value={draft}
                onChange={setDraft}
                onRun={() => run(draft)}
                catalog={catalog}
              />
            ) : null}
            <div className="flex flex-wrap items-center gap-2">
              {sql ? (
                <Button
                  size="sm"
                  title="Ctrl / ⌘ + Enter"
                  disabled={busy}
                  onClick={() => run(draft)}
                >
                  <Play /> Run
                </Button>
              ) : null}
              <Button
                size="sm"
                variant="ghost"
                aria-pressed={sql}
                className="aria-pressed:bg-tint aria-pressed:text-link"
                onClick={() => {
                  setSql(!sql);
                  keeper.keep("sql", { open: !sql });
                }}
              >
                <Code2 /> SQL
              </Button>
              {view.only ? (
                <Button
                  size="sm"
                  variant="secondary"
                  onClick={() => show({ ...view, only: undefined })}
                >
                  {view.only.column} = {shortId(view.only.value)} <X />
                </Button>
              ) : null}
              <form
                className="ml-auto"
                onSubmit={(e) => {
                  e.preventDefault();
                  show({ ...view, find });
                }}
              >
                <Input
                  type="search"
                  aria-label={`Find in ${table.name}`}
                  placeholder="Find text, an id or #12"
                  className="h-8 w-52"
                  value={find}
                  onChange={(e) => setFind(e.target.value)}
                />
              </form>
            </div>
          </div>

          {page?.unruled?.some((name) => name !== table.name) ? (
            <p className="border-b px-4 py-1.5 text-xs text-muted-foreground">
              No rule of the app is about {page.unruled.join(", ")}: empty here.
            </p>
          ) : null}
          {error ? (
            <p
              role="alert"
              className="p-4 font-mono text-sm whitespace-pre-wrap text-destructive"
            >
              {error.message}
            </p>
          ) : (
            <Result page={page} busy={busy} wrote={wrote}>
              {page ? (
                <ResultGrid
                  page={page}
                  tables={items}
                  table={table}
                  sort={ofTable ? view.sort : undefined}
                  onSort={
                    ofTable
                      ? (column) =>
                          show({
                            ...view,
                            sort: {
                              column,
                              desc:
                                view.sort?.column === column && !view.sort.desc,
                            },
                          })
                      : undefined
                  }
                  selected={selected}
                  onSelect={setSelected}
                />
              ) : null}
            </Result>
          )}

          {page && !error && page.rows.length > 0 ? (
            <footer className="flex items-center gap-2 border-t px-4 py-1.5 text-xs text-muted-foreground">
              <span>
                Rows {(ran.offset + 1).toLocaleString("en")}–
                {(ran.offset + page.rows.length).toLocaleString("en")}
                {whole && table.rows !== null ? ` of ${rowCount(table)}` : null}
              </span>
              {wrote ? null : (
                <span className="ml-auto flex gap-1">
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    aria-label="Previous page"
                    disabled={ran.offset === 0 || busy}
                    onClick={() =>
                      run(ran.sql, Math.max(0, ran.offset - PAGE_SIZE))
                    }
                  >
                    <ChevronLeft />
                  </Button>
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    aria-label="Next page"
                    disabled={!page.more || busy}
                    onClick={() => run(ran.sql, ran.offset + PAGE_SIZE)}
                  >
                    <ChevronRight />
                  </Button>
                </span>
              )}
            </footer>
          ) : null}
        </div>
        {page && selected ? (
          <RecordPanel
            catalog={catalog}
            table={table}
            page={page}
            row={selected}
            whole={ofTable}
            seen={seen}
            onSql={edit}
            onClose={() => setSelected(null)}
          />
        ) : null}
      </TabsContent>

      <AlertDialog
        open={asks}
        onOpenChange={(open) => !open && setDeclined(ran.at)}
      >
        <AlertDialogContent className="sm:max-w-lg!">
          <AlertDialogHeader>
            <AlertDialogTitle>This changes the database</AlertDialogTitle>
            <AlertDialogDescription>
              SQL goes past the app's access rules and sends no events, and
              there is no undo. {onChange}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <pre className="max-h-60 min-w-0 overflow-auto rounded-md border bg-muted p-3 font-mono text-xs whitespace-pre-wrap">
            {ran.sql}
          </pre>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              onClick={() => write.mutate(ran)}
            >
              Run it
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Tabs>
  );
}

function Result({
  page,
  busy,
  wrote,
  children,
}: {
  page: Page | undefined;
  busy: boolean;
  wrote: boolean;
  children: React.ReactNode;
}) {
  const empty = busy
    ? "Running…"
    : wrote
      ? "Done. It returned no rows."
      : page
        ? "No rows."
        : "It did not run.";
  return (
    <div aria-busy={busy} className="min-h-0 grow overflow-auto">
      {page && page.columns.length > 0 ? children : null}
      {page?.rows.length ? null : (
        <p className="p-4 text-sm text-muted-foreground">{empty}</p>
      )}
    </div>
  );
}

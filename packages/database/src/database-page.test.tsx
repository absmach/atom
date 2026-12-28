import { NavigationProvider } from "@atom/ui/navigation";
import { PaneKeeperContext, type PaneView } from "@atom/ui/pane";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type DatabaseClient, DatabaseProvider, databaseOver } from "./client";
import { DatabasePage } from "./database-page";

vi.mock("./sql-editor", () => ({
  SqlEditor: (p: { value: string; onChange: (v: string) => void }) => (
    <textarea
      aria-label="SQL"
      value={p.value}
      onChange={(e) => p.onChange(e.target.value)}
    />
  ),
}));

const column = (name: string, primary = false, references?: string) => ({
  name,
  type: "text",
  nullable: false,
  default: null,
  primary,
  references: references ?? null,
});
const tables = ["audit_logs", "shop", "human"].map((name) => ({
  name,
  app: name === "shop",
  rows: 1,
  estimated: false,
  columns: [
    column("id", true, name === "human" ? "principals" : undefined),
    column("name"),
  ],
  checks: [],
  indexes: [],
  triggers:
    name === "shop"
      ? [
          {
            name: "shop_revision",
            definition: "CREATE TRIGGER shop_revision AFTER UPDATE ON shop",
            function: null,
            enabled: true,
            built_in: true,
          },
          {
            name: "status_final",
            definition:
              "CREATE TRIGGER status_final BEFORE INSERT OR UPDATE OF status ON shop FOR EACH ROW EXECUTE FUNCTION final()",
            function: "BEGIN RAISE EXCEPTION 'over'; END",
            enabled: false,
            built_in: false,
          },
        ]
      : [],
}));

describe("DatabasePage", () => {
  let asked: { sql: string; write?: boolean; as?: unknown }[];
  let refused: Response | undefined;
  let search: URLSearchParams;
  let client: DatabaseClient;
  let left: Record<string, PaneView>;

  beforeEach(() => {
    asked = [];
    left = {};
    refused = undefined;
    search = new URLSearchParams();
    client = databaseOver("test", async (path, init) => {
      if (path === "")
        return refused ?? Response.json({ dialect: "postgres", items: tables });
      const q = JSON.parse(String(init.body));
      asked.push(q);
      if (/^delete/i.test(q.sql) && !q.write)
        return Response.json({ writes: true });
      if (/nope/.test(q.sql))
        return Response.json({ error: "no column nope" }, { status: 400 });
      if (/UNION ALL|\) callers/.test(q.sql))
        return Response.json({ rows: [["u1", "Ada", "human"]], more: false });
      if (/tenant_memberships/.test(q.sql))
        return Response.json({ rows: [["t1", "North"]], more: false });
      if (/count\(\*\)/.test(q.sql))
        return Response.json({ rows: [["0"]], more: false });
      const rows = q.write ? [] : [["s1", "Acme"]];
      return Response.json({
        columns: q.write ? [] : ["id", "name"],
        rows,
        more: false,
        changed: q.write ? 1 : null,
        names: {},
      });
    });
  });
  afterEach(cleanup);

  function show(queries = new QueryClient()) {
    render(
      <QueryClientProvider client={queries}>
        <NavigationProvider
          value={{
            Link: ({ scroll: _, replace: __, ...link }) => <a {...link} />,
            pathname: "/database",
            search,
            navigate: () => {},
          }}
        >
          <DatabaseProvider value={{ client, path: "/database", tenant: null }}>
            <PaneKeeperContext
              value={{
                load: (name) => left[name] ?? {},
                keep: (name, view) => {
                  left[name] = view;
                },
              }}
            >
              <DatabasePage />
            </PaneKeeperContext>
          </DatabaseProvider>
        </NavigationProvider>
      </QueryClientProvider>,
    );
  }
  /** The query's editor, opened when it is not yet. */
  async function editing() {
    if (!screen.queryByLabelText("SQL"))
      await userEvent.click(await screen.findByRole("button", { name: "SQL" }));
    return screen.findByLabelText("SQL");
  }
  async function run(sql: string) {
    const editor = await editing();
    await userEvent.clear(editor);
    await userEvent.type(editor, sql);
    await userEvent.click(screen.getByRole("button", { name: "Run" }));
  }

  it("leaves the editor as it was last left", async () => {
    show();
    await editing();
    cleanup();
    show();
    expect(await screen.findByLabelText("SQL")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "SQL" }));
    cleanup();
    show();
    await screen.findByText("Acme");
    expect(screen.queryByLabelText("SQL")).toBeNull();
  });

  it("opens the app's first table, and the others only when asked", async () => {
    show();
    expect(await screen.findByText("Acme")).toBeTruthy();
    expect(asked[0].sql).toBe('SELECT * FROM "shop" ORDER BY "id"');
    expect(screen.queryByRole("link", { name: /audit_logs/ })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: /Other/ }));
    expect(screen.getByRole("link", { name: /audit_logs/ })).toBeTruthy();
  });

  it("says how many rows the whole table has, and not for a query of its own", async () => {
    show();
    expect(await screen.findByText("Rows 1–1 of 1")).toBeTruthy();
    await run('SELECT * FROM "shop" WHERE "name" = \'Acme\'');
    expect(await screen.findByText("Rows 1–1")).toBeTruthy();
  });

  it("runs on Ctrl + Enter from the find box too, and only once", async () => {
    show();
    await screen.findByText("Acme");
    const editor = await editing();
    await userEvent.clear(editor);
    await userEvent.type(editor, "SELECT 2");
    const before = asked.length;
    await userEvent.click(screen.getByLabelText("Find in shop"));
    await userEvent.keyboard("{Control>}{Enter}{/Control}");
    await waitFor(() =>
      expect(asked.slice(before).map((q) => q.sql)).toEqual(["SELECT 2"]),
    );
  });

  it("asks before it changes anything", async () => {
    show();
    await screen.findByText("Acme");
    await run("DELETE FROM shop");
    await screen.findByText("This changes the database");
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(asked.some((q) => q.write)).toBe(false);

    await userEvent.click(screen.getByRole("button", { name: "Run" }));
    await userEvent.click(
      await screen.findByRole("button", { name: "Run it" }),
    );
    expect(await screen.findByText("Done. It returned no rows.")).toBeTruthy();
    expect(asked.filter((q) => q.write).map((q) => q.sql)).toEqual([
      "DELETE FROM shop",
    ]);
  });

  it("makes what other views read old after a write, and not the write", async () => {
    const queries = new QueryClient();
    show(queries);
    await screen.findByText("Acme");
    await run("DELETE FROM shop");
    await userEvent.click(
      await screen.findByRole("button", { name: "Run it" }),
    );
    await screen.findByText("Done. It returned no rows.");
    const views = queries
      .getQueryCache()
      .findAll({ queryKey: ["database-query"] });
    const of = (sql: string) =>
      views.find((q) => (q.queryKey[2] as { sql: string }).sql === sql);
    await waitFor(() =>
      expect(
        of('SELECT * FROM "shop" ORDER BY "id"')?.state.isInvalidated,
      ).toBe(true),
    );
    expect(of("DELETE FROM shop")?.state.isInvalidated).toBe(false);
    // The write is not read again.
    expect(
      asked.filter((q) => q.sql === "DELETE FROM shop" && !q.write),
    ).toHaveLength(1);
  });

  it("says what the database runs by itself, the app's own first", async () => {
    show();
    await userEvent.click(await screen.findByRole("tab", { name: "Triggers" }));
    const [own, atoms] = screen
      .getByRole("tabpanel", { name: "Triggers" })
      .querySelectorAll("li");
    expect(own.textContent).toContain(
      "status_finalbefore insert or update of statusDisabled",
    );
    expect(own.textContent).toContain("RAISE EXCEPTION 'over'");
    expect(atoms.textContent).toContain("shop_revisionafter updateBuilt-in");
    expect(atoms.querySelector("details")).toBeNull();
  });

  it("runs no SQL from its address", async () => {
    search = new URLSearchParams(
      "table=shop&column=name&value=' OR 1=1&sql=DELETE FROM shop",
    );
    show();
    await waitFor(() => expect(asked).toHaveLength(1));
    expect(asked[0].sql).toContain(`"name" = ''' OR 1=1'`);
  });

  it("says what the database finds wrong", async () => {
    show();
    await screen.findByText("Acme");
    await run("SELECT nope");
    expect((await screen.findByRole("alert")).textContent).toBe(
      "no column nope",
    );
  });

  it("writes the change of a value, and leaves running it to a person", async () => {
    show();
    await userEvent.click(await screen.findByText("Acme"));
    await userEvent.click(screen.getByRole("button", { name: "Change name" }));
    const editor = screen.getByLabelText("SQL") as HTMLTextAreaElement;
    expect(editor.value).toContain(`UPDATE "shop"\nSET "name" = 'Acme'`);
    expect(asked.every((q) => q.sql.startsWith("SELECT"))).toBe(true);
  });

  it("shows what someone else may read, with nothing to change", async () => {
    Element.prototype.scrollIntoView = vi.fn();
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    show();
    await screen.findByText("Acme");
    await userEvent.click(screen.getByRole("button", { name: "View as" }));
    await userEvent.click(screen.getByRole("combobox", { name: "Who" }));
    await userEvent.click(await screen.findByRole("option", { name: /Ada/ }));
    const view = await screen.findByRole("button", { name: "View as Ada" });
    await waitFor(() => expect(view).toHaveProperty("disabled", false));
    const before = asked.length;
    expect(asked.every((q) => q.as === undefined)).toBe(true);
    await userEvent.click(view);

    expect(await screen.findByText("Sees 0 of 1 rows")).toBeTruthy();
    expect((await screen.findByRole("status")).textContent).toContain(
      "Viewing as Ada in North",
    );
    expect(screen.queryByRole("button", { name: "Insert row" })).toBeNull();
    await userEvent.click(await screen.findByText("Acme"));
    expect(screen.queryByRole("button", { name: "Change name" })).toBeNull();
    const since = asked.slice(before);
    expect(since.length).toBeGreaterThan(1);
    for (const q of since) expect(q.as).toEqual({ caller: "u1", tenant: "t1" });

    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(screen.getByRole("button", { name: "Insert row" })).toBeTruthy();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("tells who may not from where it is off", async () => {
    refused = Response.json({ error: "forbidden" }, { status: 403 });
    show();
    expect(await screen.findByText("For platform administrators")).toBeTruthy();
    cleanup();
    refused = Response.json({ error: "it is off" }, { status: 404 });
    show();
    expect(await screen.findByText("it is off")).toBeTruthy();
  });
});

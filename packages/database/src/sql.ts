export type Dialect = "postgres" | "sqlite";

export type DbColumn = {
  name: string;
  type: string;
  nullable: boolean;
  default: string | null;
  primary: boolean;
  /** The table whose record it names. */
  references: string | null;
};

export type DbTrigger = {
  name: string;
  definition: string;
  /** The function it runs; SQLite has what runs in the definition. */
  function: string | null;
  enabled: boolean;
  /** Atom or Proton makes it, not the app's migrations. */
  built_in: boolean;
};

export type DbTable = {
  name: string;
  app: boolean;
  /** The model whose records it holds. */
  model: string | null;
  rows: number | null;
  estimated: boolean;
  columns: DbColumn[];
  checks: string[];
  indexes: { name: string; definition: string; unique: boolean }[];
  triggers: DbTrigger[];
};

export type Catalog = { dialect: Dialect; items: DbTable[] };

/** Every value as text; `null` is NULL. */
export type Row = (string | null)[];

export type Page = {
  columns: string[];
  rows: Row[];
  more: boolean;
  changed: number | null;
  names: Record<string, Record<string, { table: string; label: string }>>;
  /** Tables no rule of the app is about: seen as someone else, empty. */
  unruled?: string[];
};

/** Whom SQL runs as, and the tenant they work in; none is outside any. */
export type SeenAs = {
  caller: { id: string; name: string };
  tenant: { id: string; name: string } | null;
};

/** How a query says it. */
export function asCaller(seen: SeenAs | null) {
  return seen
    ? { as: { caller: seen.caller.id, tenant: seen.tenant?.id ?? null } }
    : {};
}

/** `writes`: it did not run, as it would change the database. */
export type Answer = Page | { writes: true };

export type Naming = { column: string; table: string; label: string };

/** Which rows of a table to show. */
export type View = {
  only?: { column: string; value: string };
  find?: string;
  sort?: { column: string; desc: boolean };
};

/** The table every kind of caller has its id in. */
const PRINCIPALS = "principals";
const LABELS = ["name", "title", "label", "subject", "email", "alias"];
const UUID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;
/** What the id of a record from a Proton seed starts with. */
const SEEDED = "00000000-0000-4000-8000-";
/** The server cuts longer values, so they cannot be written back. */
const WHOLE = 20_000;

export function ident(name: string) {
  return `"${name.replaceAll('"', '""')}"`;
}

/** `value` of a column of type `type`, as SQL. */
export function literal(value: string | null, type: string, dialect: Dialect) {
  if (value === null) return "NULL";
  if (dialect === "sqlite" && type === "blob") {
    if (UUID.test(value)) return `x'${value.replaceAll("-", "")}'`;
    if (/^x'([0-9a-f]{2})*'$/i.test(value)) return value;
  }
  return `'${value.replaceAll("'", "''")}'`;
}

function column(table: DbTable, name: string) {
  return table.columns.find((c) => c.name === name);
}

function equals(c: DbColumn, value: string | null, dialect: Dialect) {
  if (value === null) return `${ident(c.name)} IS NULL`;
  return `${ident(c.name)} = ${literal(value, c.type, dialect)}`;
}

/** The query for those SQL can run as, by name. */
export function callersSql(tables: DbTable[], find: string, dialect: Dialect) {
  const each = callers(tables).flatMap((t) => {
    const name = column(t, "name");
    if (!name) return [];
    const where = ["status = 'active'", "deleted_at IS NULL"];
    if (find) where.push(contains(name, find, dialect));
    return `SELECT id, name, kind FROM ${ident(t.name)} WHERE ${where.join(" AND ")}`;
  });
  return each.length
    ? `SELECT * FROM (\n${each.join("\nUNION ALL ")}\n) callers\nORDER BY name, id`
    : null;
}

/** The query for one caller, whatever their state. */
export function callerSql(tables: DbTable[], id: string, dialect: Dialect) {
  const each = callers(tables).flatMap((t) => {
    const key = column(t, "id");
    return key && column(t, "name")
      ? `SELECT id, name, kind FROM ${ident(t.name)} WHERE ${equals(key, id, dialect)}`
      : [];
  });
  return each.join("\nUNION ALL ") || null;
}

/** The query for the tenants a caller belongs to: its own, and those it is an
 * active member of. */
export function tenantsSql(
  tables: DbTable[],
  caller: string,
  dialect: Dialect,
) {
  const id = literal(caller, dialect === "sqlite" ? "blob" : "uuid", dialect);
  const of = [
    `SELECT tenant_id FROM tenant_memberships WHERE principal_id = ${id} AND status = 'active'`,
    ...callers(tables)
      .filter((t) => column(t, "tenant_id"))
      .map((t) => `SELECT tenant_id FROM ${ident(t.name)} WHERE id = ${id}`),
  ];
  return `SELECT id, name FROM tenants\nWHERE id IN (\n${of.join("\nUNION ")}\n)\nORDER BY name`;
}

/** The query for the rows of `view`. */
export function selectSql(table: DbTable, view: View, dialect: Dialect) {
  const where: string[] = [];
  const only = view.only && column(table, view.only.column);
  if (view.only && only) where.push(equals(only, view.only.value, dialect));

  const find = view.find
    ?.trim()
    .replace(
      /^#(\d+)$/,
      (_, n) => SEEDED + Number(n).toString(16).padStart(12, "0"),
    );
  if (find) {
    const any = UUID.test(find)
      ? table.columns
          .filter((c) => c.type === "uuid" || c.type === "blob")
          .map((c) => equals(c, find, dialect))
      : table.columns
          .filter((c) => c.type !== "bytea" && c.type !== "blob")
          .map((c) => contains(c, find, dialect));
    where.push(any.length ? `(${any.join("\n    OR ")})` : "false");
  }

  const order: string[] = [];
  if (view.sort && column(table, view.sort.column)) {
    order.push(`${ident(view.sort.column)}${view.sort.desc ? " DESC" : ""}`);
  } else if (column(table, "created_at")) {
    order.push(`"created_at" DESC`);
  }
  // Last, so that one page follows the other.
  for (const c of table.columns) {
    if (c.primary && c.name !== view.sort?.column) order.push(ident(c.name));
  }

  const line = where.length ? "\n" : " ";
  return [
    `SELECT * FROM ${ident(table.name)}`,
    where.length ? `${line}WHERE ${where.join("\n  AND ")}` : "",
    order.length ? `${line}ORDER BY ${order.join(", ")}` : "",
  ].join("");
}

function contains(c: DbColumn, text: string, dialect: Dialect) {
  const like = text.replaceAll("'", "''").replace(/[!%_]/g, "!$&");
  if (dialect === "sqlite")
    return `${ident(c.name)} LIKE '%${like}%' ESCAPE '!'`;
  return `${ident(c.name)}::text ILIKE '%${like}%' ESCAPE '!'`;
}

/** Whether `sql` gives whole rows of `table`, so that one can be changed. */
export function givesRowsOf(table: DbTable, sql: string) {
  const from = `select * from ${ident(table.name)}`.toLowerCase();
  const text = sql.trim().replace(/\s+/g, " ").toLowerCase();
  const rest = text.slice(from.length);
  return text.startsWith(from) && /^($|;| (where|order|limit)\b)/.test(rest);
}

/** The condition that finds `row` again; none without a primary key. */
function rowWhere(table: DbTable, page: Page, row: Row, dialect: Dialect) {
  const keys = table.columns.filter((c) => c.primary);
  const at = keys.map((c) => page.columns.indexOf(c.name));
  if (!keys.length || at.includes(-1)) return undefined;
  return keys.map((c, i) => equals(c, row[at[i]], dialect)).join(" AND ");
}

/** A statement that sets `name` of `row` to what it is, to be edited. */
export function updateSql(
  table: DbTable,
  page: Page,
  row: Row,
  name: string,
  dialect: Dialect,
) {
  const where = rowWhere(table, page, row, dialect);
  const c = column(table, name);
  const value = row[page.columns.indexOf(name)];
  if (!where || !c || c.primary || (value?.length ?? 0) > WHOLE)
    return undefined;
  return `UPDATE ${ident(table.name)}\nSET ${ident(name)} = ${literal(value, c.type, dialect)}\nWHERE ${where}`;
}

export function deleteSql(
  table: DbTable,
  page: Page,
  row: Row,
  dialect: Dialect,
) {
  const where = rowWhere(table, page, row, dialect);
  return where && `DELETE FROM ${ident(table.name)}\nWHERE ${where}`;
}

/** An INSERT with a place for each column that needs a value. */
export function insertSql(table: DbTable) {
  const needed = table.columns.filter((c) => !c.nullable && c.default === null);
  const columns = needed.length ? needed : table.columns;
  const names = columns.map((c) => ident(c.name)).join(", ");
  const values = columns.map((c) => `  NULL -- ${c.name}: ${c.type}`);
  const lines = values.map((v, i) =>
    i < values.length - 1 ? v.replace("NULL", "NULL,") : v,
  );
  return `INSERT INTO ${ident(table.name)} (${names})\nVALUES (\n${lines.join("\n")}\n)`;
}

/** The table a result's column names records of: as `of` has it, or, in a
 * query of one's own, as every table with such a column does. */
export function referenceOf(tables: DbTable[], of: DbTable, name: string) {
  const own = column(of, name);
  if (own) return own.name === "id" ? null : own.references;
  const all = new Set(tables.flatMap((t) => column(t, name)?.references ?? []));
  return all.size === 1 ? [...all][0] : null;
}

/** The tables of each kind of caller. */
function callers(tables: DbTable[]) {
  return tables.filter((t) => column(t, "id")?.references === PRINCIPALS);
}

function label(table: DbTable) {
  return LABELS.find((name) => column(table, name));
}

/** What the server should call the records that `of`'s columns name. */
export function namings(tables: DbTable[], of: DbTable): Naming[] {
  const names = new Set(
    tables.flatMap((t) =>
      t.columns.filter((c) => c.references).map((c) => c.name),
    ),
  );
  return [...names].flatMap((name) => {
    const to = referenceOf(tables, of, name);
    const targets =
      to === PRINCIPALS ? callers(tables) : tables.filter((t) => t.name === to);
    return targets.flatMap((t) => {
      const by = label(t);
      return by ? [{ column: name, table: t.name, label: by }] : [];
    });
  });
}

export type Incoming = { table: string; column: string };

/** The columns, in any table, that name records of `of`. */
export function incoming(tables: DbTable[], of: DbTable): Incoming[] {
  const targets = [of.name];
  if (callers(tables).includes(of)) targets.push(PRINCIPALS);
  return tables.flatMap((t) =>
    t.columns
      .filter(
        (c) =>
          c.references &&
          targets.includes(c.references) &&
          // A caller's own row in `principals` is itself.
          !(c.name === "id" && c.references === PRINCIPALS),
      )
      .map((c) => ({ table: t.name, column: c.name })),
  );
}

/** How many records name the record `id` of `of`, a row for each of
 * `from`. */
export function incomingSql(
  tables: DbTable[],
  from: Incoming[],
  id: string,
  dialect: Dialect,
) {
  const counts = from.flatMap((f, i) => {
    const c = tables
      .find((t) => t.name === f.table)
      ?.columns.find((c) => c.name === f.column);
    return c
      ? `SELECT ${i} AS place, count(*) AS records FROM ${ident(f.table)} WHERE ${equals(c, id, dialect)}`
      : [];
  });
  return counts.join("\nUNION ALL ");
}

/** An id as a person reads it: a seeded record's by the number its seed file
 * gives it, another by its start. */
export function shortId(value: string) {
  if (value.startsWith(SEEDED)) {
    return `#${Number.parseInt(value.slice(SEEDED.length), 16)}`;
  }
  return UUID.test(value) ? `${value.slice(0, 8)}…` : value;
}

/** The query for the records of `table` by what they are called, and one of
 * them by its id: its id, then its name. */
export function recordsSql(
  table: DbTable,
  find: string,
  dialect: Dialect,
  id?: string,
) {
  const name = column(table, label(table) ?? "id");
  const key = column(table, "id");
  if (!name || !key) return null;
  const where = id
    ? equals(key, id, dialect)
    : UUID.test(find)
      ? equals(key, find, dialect)
      : find && name !== key
        ? contains(name, find, dialect)
        : null;
  return [
    `SELECT id, ${ident(name.name)} FROM ${ident(table.name)}`,
    where ? `WHERE ${where}` : null,
    `ORDER BY 2, 1`,
  ]
    .filter(Boolean)
    .join("\n");
}

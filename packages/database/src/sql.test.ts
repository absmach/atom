import { describe, expect, it } from "vitest";
import {
  asCaller,
  callersSql,
  type DbColumn,
  type DbTable,
  deleteSql,
  givesRowsOf,
  incoming,
  incomingSql,
  insertSql,
  literal,
  namings,
  type Page,
  referenceOf,
  selectSql,
  shortId,
  tenantsSql,
  updateSql,
} from "./sql";

function column(name: string, type = "text", more: Partial<DbColumn> = {}) {
  return {
    name,
    type,
    nullable: false,
    default: null,
    primary: name === "id",
    references: null,
    ...more,
  };
}

function table(name: string, columns: DbColumn[]): DbTable {
  const facts = { model: null, app: true, rows: 0, estimated: false };
  return { name, columns, checks: [], indexes: [], triggers: [], ...facts };
}

const human = table("human", [
  column("id", "uuid", { references: "principals" }),
  column("name"),
]);
const principals = table("principals", [column("id", "uuid")]);
const order = table("order", [
  column("id", "uuid", { default: "gen_random_uuid()" }),
  column("customer_id", "uuid", { references: "human" }),
  column("status"),
  column("note", "text", { nullable: true }),
]);
const grant = table("grants", [
  column("id", "uuid"),
  column("holder_id", "uuid", { references: "principals" }),
]);
const all = [grant, human, order, principals];
const id = "11111111-1111-4111-8111-111111111111";
const page: Page = {
  columns: ["id", "customer_id", "status", "note"],
  rows: [[id, id, "it's open", null]],
  more: false,
  changed: null,
  names: {},
};

describe("the SQL for a table", () => {
  it("orders by the primary key last, so that pages follow each other", () => {
    expect(selectSql(order, {}, "postgres")).toBe(
      'SELECT * FROM "order" ORDER BY "id"',
    );
    const sort = { column: "status", desc: true };
    expect(selectSql(order, { sort }, "postgres")).toBe(
      'SELECT * FROM "order" ORDER BY "status" DESC, "id"',
    );
  });

  it("takes what a person looks for as text, never as SQL", () => {
    const sql = selectSql(human, { find: "50%' OR 1=1 --" }, "postgres");
    expect(sql).toContain(`"name"::text ILIKE '%50!%'' OR 1=1 --%' ESCAPE '!'`);
    const only = { column: "name", value: "'; DROP TABLE human; --" };
    expect(selectSql(human, { only }, "sqlite")).toContain(
      `"name" = '''; DROP TABLE human; --'`,
    );
    // A column the table does not have is not looked at.
    const none = { column: 'x" = 1 --', value: "1" };
    expect(selectSql(human, { only: none }, "sqlite")).not.toContain("WHERE");
  });

  it("finds an id, and a seeded record by its number", () => {
    expect(selectSql(human, { find: id }, "postgres")).toContain(
      `WHERE ("id" = '${id}')`,
    );
    const seeded = "00000000-0000-4000-8000-00000000012c";
    expect(shortId(seeded)).toBe("#300");
    expect(selectSql(human, { find: "#300" }, "postgres")).toContain(seeded);
  });

  it("writes an id of SQLite as its bytes", () => {
    expect(literal(id, "blob", "sqlite")).toBe(
      "x'11111111111141118111111111111111'",
    );
    expect(literal("x'00ff'", "blob", "sqlite")).toBe("x'00ff'");
    expect(literal("x'00' OR 1", "blob", "sqlite")).toBe("'x''00'' OR 1'");
  });

  it("changes one value of one record", () => {
    const [row] = page.rows;
    expect(updateSql(order, page, row, "status", "postgres")).toBe(
      `UPDATE "order"\nSET "status" = 'it''s open'\nWHERE "id" = '${id}'`,
    );
    expect(updateSql(order, page, row, "note", "postgres")).toContain(
      '"note" = NULL',
    );
    expect(updateSql(order, page, row, "id", "postgres")).toBeUndefined();
    expect(deleteSql(order, page, row, "postgres")).toBe(
      `DELETE FROM "order"\nWHERE "id" = '${id}'`,
    );
    const partial = { ...page, columns: ["x", "customer_id", "status", "y"] };
    expect(deleteSql(order, partial, row, "postgres")).toBeUndefined();
    expect(insertSql(order)).toBe(
      'INSERT INTO "order" ("customer_id", "status")\nVALUES (\n  NULL, -- customer_id: uuid\n  NULL -- status: text\n)',
    );
  });

  it("knows whole rows of the table from any other query", () => {
    const whole = (sql: string) => givesRowsOf(order, sql);
    expect(whole('select *\nfrom "order"\nwhere status = 1;')).toBe(true);
    expect(whole('SELECT * FROM "order"')).toBe(true);
    expect(whole('SELECT * FROM "order_line"')).toBe(false);
    expect(whole('SELECT * FROM "order" JOIN human ON true')).toBe(false);
    expect(whole('SELECT id FROM "order"')).toBe(false);
  });
});

describe("viewing as someone else", () => {
  const device = table("device", [
    column("id", "uuid", { references: "principals" }),
    column("name"),
    column("tenant_id", "uuid"),
  ]);

  it("finds the active callers of every kind by name", () => {
    const sql = callersSql([...all, device], "o'n", "postgres");
    expect(sql).toContain(`FROM "human" WHERE status = 'active'`);
    expect(sql).toContain('UNION ALL SELECT id, name, kind FROM "device"');
    expect(sql?.split(`ILIKE '%o''n%'`)).toHaveLength(3);
    expect(sql).not.toContain('"order"');
    expect(callersSql([order], "", "postgres")).toBeNull();
  });

  it("offers a caller's own tenant and those it is a member of", () => {
    const sql = tenantsSql([...all, device], id, "postgres");
    expect(sql).toContain(`principal_id = '${id}' AND status = 'active'`);
    expect(sql).toContain(`SELECT tenant_id FROM "device" WHERE id = '${id}'`);
    expect(sql).not.toContain('"human"');
    expect(tenantsSql(all, id, "sqlite")).toContain(
      `principal_id = x'${id.replaceAll("-", "")}'`,
    );
  });

  it("says whom a query runs as only when it is someone else", () => {
    const caller = { id, name: "Ada" };
    expect(asCaller(null)).toEqual({});
    expect(asCaller({ caller, tenant: null })).toEqual({
      as: { caller: id, tenant: null },
    });
  });
});

describe("references", () => {
  it("name a caller of any kind by its own table", () => {
    expect(referenceOf(all, order, "customer_id")).toBe("human");
    expect(referenceOf(all, order, "holder_id")).toBe("principals");
    expect(namings(all, grant)).toContainEqual({
      column: "holder_id",
      table: "human",
      label: "name",
    });
  });

  it("are counted from the other side", () => {
    const from = incoming(all, human);
    expect(from).toEqual([
      { table: "grants", column: "holder_id" },
      { table: "order", column: "customer_id" },
    ]);
    const sql = incomingSql(all, from, id, "postgres");
    expect(sql.split("UNION ALL")).toHaveLength(2);
    expect(sql).toContain(`FROM "order" WHERE "customer_id" = '${id}'`);
  });
});

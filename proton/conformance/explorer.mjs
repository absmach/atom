// Atom and `proton serve` answer the same about the same database.
//
//   node conformance/explorer.mjs <Atom's address> <address proton serve printed>
//
// Both must be on one project's database: `proton run <dir>`, then
// `proton serve <dir>`. Nothing is left changed.

const [atom, studio] = process.argv.slice(2);
if (!studio) {
  console.error("usage: explorer.mjs <http://atom> <http://studio/#token=...>");
  process.exit(2);
}

const signIn = await fetch(`${atom}/auth/login`, {
  method: "POST",
  headers: { "content-type": "application/json" },
  body: JSON.stringify({
    identifier: process.env.ATOM_ADMIN_IDENTIFIER ?? "admin",
    secret: process.env.ATOM_ADMIN_SECRET ?? "atom-development",
    kind: "password",
  }),
});
const session = await signIn.json();
if (!signIn.ok) throw new Error(`cannot sign in: ${JSON.stringify(session)}`);

const at = new URL(studio);
const token = new URLSearchParams(at.hash.slice(1)).get("token");
const both = [
  { base: `${atom}/database`, token: session.token ?? session.access_token },
  { base: `${at.origin}/api/database`, token },
];

async function ask(side, body) {
  const response = await fetch(side.base + (body ? "/query" : ""), {
    method: body ? "POST" : "GET",
    headers: {
      authorization: `Bearer ${side.token}`,
      "content-type": "application/json",
    },
    body: body && JSON.stringify(body),
  });
  const { error, ...answer } = await response.json();
  return { status: response.status, error, ...answer };
}

// The same whatever order an object's keys came in.
const text = (v) =>
  JSON.stringify(v, (_, v) =>
    v && typeof v === "object" && !Array.isArray(v)
      ? Object.fromEntries(Object.entries(v).sort(([a], [b]) => (a < b ? -1 : 1)))
      : v,
  );

let asked = 0;
let differ = 0;
async function same(what, body) {
  const [a, b] = await Promise.all(both.map((side) => ask(side, body)));
  asked += 1;
  if (text(a) !== text(b)) {
    differ += 1;
    console.log(`DIFFERENT ${what}\n  atom   ${text(a).slice(0, 600)}\n  studio ${text(b).slice(0, 600)}`);
  }
  return a;
}

// Rows of these change as Atom is asked.
const MOVING = ["audit_logs", "sessions", "refresh_tokens", "credentials", "proton_seeds"];
const [mine, theirs] = await Promise.all(both.map((side) => ask(side)));
for (const c of [mine, theirs])
  c.items = (c.items ?? []).map((t) => (MOVING.includes(t.name) ? { ...t, rows: null } : t));
asked += 1;
if (text(mine) !== text(theirs)) {
  differ += 1;
  const other = new Map(theirs.items.map((t) => [t.name, t]));
  for (const t of mine.items)
    if (text(t) !== text(other.get(t.name)))
      console.log(`DIFFERENT table ${t.name}\n  atom   ${text(t)}\n  studio ${text(other.get(t.name))}`);
}

const ident = (name) => `"${name}"`;
const app = mine.items.filter((t) => t.app);
const label = (table) => {
  const t = mine.items.find((x) => x.name === table);
  return ["name", "title", "label", "email"].find((l) => t?.columns.some((c) => c.name === l));
};
const page = (t, more) => ({
  sql: `SELECT * FROM ${ident(t.name)} ORDER BY id`,
  limit: 20,
  names: t.columns
    .filter((c) => c.references && label(c.references))
    .map((c) => ({ column: c.name, table: c.references, label: label(c.references) })),
  ...more,
});

// What a table holds is the same code on both sides. What each side does by
// itself is reading rows, paging, naming records, and finding out who asks.
const full = app.filter((t) => t.rows > 3 && t.columns.length > 5).slice(0, 2);
for (const t of full) {
  await same(`rows of ${t.name}`, page(t));
  await same(`the next rows of ${t.name}`, page(t, { offset: 2, limit: 3 }));
}
const people = await same("the callers", {
  sql: "SELECT m.principal_id, m.tenant_id FROM tenant_memberships m ORDER BY 1, 2",
  limit: 1,
});
const callers = people.rows.map(([caller, tenant]) => ({ caller, tenant }));
callers.push({ ...callers[0], tenant: null });
callers.push({ caller: "00000000-0000-0000-0000-000000000001", tenant: null });
for (const as of callers) await same(`as ${text(as)}`, page(full[0], { as }));

const as = callers[0];
const first = ident(app[0].name);
for (const [sql, more] of [
  ["SELECT 1 AS one, NULL AS none, 1.5 AS part, 'it''s' AS text"],
  ["SELECT count(*) FROM tenants; -- all"],
  ["EXPLAIN SELECT 1"],
  ["VALUES (1, 'a'), (2, 'b')"],
  [""],
  ["-- nothing"],
  ["1"],
  ["SELECT nothing_here"],
  ["SELECT * FROM nowhere"],
  ["SELEC 1"],
  ["SELECT 1; SELECT 2"],
  [`DELETE FROM ${first}`],
  [`WITH gone AS (SELECT 1) DELETE FROM ${first}`],
  [`DROP TABLE ${first}`],
  [`DELETE FROM ${first} WHERE 1 = 0`, { write: true }],
  [`DELETE FROM ${first}; SELECT nothing_here`, { write: true }],
  ["CREATE TEMP TABLE a (b INT); INSERT INTO a VALUES (1), (2); SELECT * FROM a", { write: true }],
  [`DELETE FROM ${first}`, { as }],
  [`DELETE FROM ${first}`, { as, write: true }],
  ["SELECT count(*) FROM credentials", { as }],
  ["SELECT * FROM main.tenants", { as }],
  ["SELECT * FROM public.tenants", { as }],
  ["SELECT t.name, m.roles FROM tenants t JOIN tenant_memberships m ON m.tenant_id = t.id ORDER BY 1, 2", { as }],
  ["SELECT 1", { as: { caller: "11111111-1111-4111-8111-111111111111", tenant: null } }],
  ["SELECT 1", { as: { caller: "no id", tenant: null } }],
])
  await same(`${sql} ${text(more ?? {})}`, { sql, ...more });

console.log(`${asked} questions, ${differ} answers differ (${mine.dialect})`);
process.exit(differ ? 1 : 0);

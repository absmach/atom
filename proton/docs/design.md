# Proton — design

Proton is a **formal verifier and compiler** for application data models and
access rules, the kernel described in the
[Atom Framework Brief](https://claude.ai/artifact/JMcC5mBCQVp3JjaZBBT4W9).
It is standalone for now and is meant to become Atom's kernel: one crate,
`proton`, in Atom's workspace (see "Proton inside Atom" below).

Agents write the schema and the rules. Proton **proves** what they wrote:
every property is checked for every caller, every record and every action, by
translating the rules into logic and handing them to an SMT solver. A property
either holds, or Proton returns a concrete counterexample. Tests only cover the
cases someone thought of; Proton covers the ones nobody did.

From a directory of Cedar files (a schema and policies) Proton produces:

- one typed **Schema IR**, the single model of the app;
- **proofs**: built-in safety properties plus properties the project declares,
  each with a proof result or a counterexample;
- a **semantic diff** between two versions of the rules: exactly which access
  was gained or lost, and under what condition;
- **SQL** for Postgres and SQLite (tables, constraints, migrations) and the
  access filters, lowered from the same logic that was proved;
- an in-memory **evaluator** with explanations, tested to agree with the SQL
  and with the solver encoding;
- **Studio**, a desktop app to see the data model, inspect what was
  generated, read proofs and counterexamples, and run everything against SQLite
  or Postgres.

Out of scope: the Atom runtime (gateway, sessions, WASM functions, events,
files). Proton is what that runtime will embed.

## Proton inside Atom

Proton is meant to become one crate of Atom: its kernel. It reads the
project's models and access rules together and turns them into one checked
**app model**: the data model, the access layer over it, and the evidence that
the access layer does what the project says. Atom then binds that app model to
storage, APIs and code.

```mermaid
flowchart LR
  author["Agents and people<br/>write the project"]

  subgraph src["Project sources (in the repository)"]
    models["schema/*.cedarschema<br/>models, tenant, roles"]
    rules["schema/*.cedar<br/>access policies"]
    props["access.props.cedar<br/>access.tests.toml"]
  end

  subgraph proton["proton crate: pure, no I/O"]
    compile["compile<br/>resolve models, generate Cedar schema,<br/>validate rules with Cedar"]
    sir["Schema IR<br/>the data model"]
    pir["Policy IR + Cedar policies<br/>the access layer"]
    out_sql["SQL<br/>tables, migrations, row filters"]
    out_dec["decide<br/>Cedar authorizer, explain"]
    out_proof["prove, diff, test<br/>Z3: proofs or counterexamples"]
    compile --> sir & pir
    sir --> out_sql
    pir --> out_sql & out_dec & out_proof
  end

  subgraph atom["Atom runtime: binds the app model"]
    repo["Repository<br/>Postgres / SQLite, tenant guard<br/>and access filter in every query"]
    gw["Gateway<br/>GraphQL, REST, realtime, MCP<br/>built from the Schema IR"]
    wasm["WASM functions<br/>hooks, endpoints, jobs<br/>written by agents"]
    mods["Modules<br/>identity, tenancy, files,<br/>events, audit"]
  end

  author --> src
  src --> compile
  out_sql --> repo
  out_dec --> repo
  sir --> gw
  gw --> repo
  wasm --> repo
  mods --> repo
  out_proof -.->|"gate: a change ships only when it proves<br/>and any widened access is approved"| atom
```

**What Proton owns.** Everything that can be decided from the sources alone:

| Proton produces | Atom uses it for |
|---|---|
| Schema IR: models, fields, relations, tenant scope, roles | tables and migrations; the GraphQL, REST and MCP types; SDK bindings for functions |
| Cedar schema and policies, validated | deciding single requests (`Engine::decide`), with the deciding policy named |
| Policy IR, folded per caller and lowered to SQL | row filters on every list, search and subscription; the rule inside every `UPDATE` and `DELETE` |
| proofs, semantic diff, test results | the build gate: no self-granted access and declared properties must hold; new access needs a person's approval |

**What Atom owns.** Everything with I/O or a process: connections, the
repository that runs Proton's SQL, the gateway, sessions and tokens, the WASM
host, modules, events and audit. Atom calls Proton through a small surface:
`compile(sources)`, `Engine::decide`, `sql::filter`, `Verifier::{builtins,
properties, diff}` and `cases::run`.

**One rule makes the pair safe: data is reached only through the repository.**
The gateway's resolvers, the built-in modules and the WASM functions all call
the repository, as the caller or as a named service identity, so every path
gets the tenant guard and the proved rules. A function cannot open its own
database connection.

**How agents change the app.** WASM functions add behaviour at runtime; they
do not rewrite the app model. A change to models, rules or functions is a
change to the repository's sources, and it goes through Proton before Atom
loads it:

1. An agent edits schema, rules or a function.
2. Proton compiles and validates it, runs the built-in proofs and the
   project's properties, runs the tests, and diffs the access against the
   running version.
3. If anything is refuted, the agent gets the counterexample and fixes it. If
   access widened, the change waits for a person.
4. Atom swaps in the new app model, GraphQL schema and functions at once;
   requests already running finish on the old version.

**Why the boundary sits here.** Proton stays pure, so it also builds to
WebAssembly for Studio and the editor, and every guarantee it gives can be
checked without a database. The solver sits behind the `Solver` trait, so
Atom can ship Z3 compiled in and later add Cedar's own analyser with cvc5
(§9.1).

---

## 1. What Proton guarantees

Formal claims are only useful when their limits are stated. Every report
Proton prints carries this contract.

| Result | Meaning |
|---|---|
| **Proved** | The property holds for every caller, record, field value, role assignment and time, under the stated semantics (section 4) and assumptions |
| **Refuted** | The property fails, and Proton shows a concrete caller, record(s) and action that break it. The counterexample is replayed through the evaluator before it is reported |
| **Unknown** | The solver timed out or returned unknown. Never reported as passing; CI treats it as failure unless the property is marked `allow_unknown` |

**Trusted base.** A proof is a proof of the Policy IR under the SMT encoding.
Proton reduces the distance from that to real behaviour in four ways:

1. **One source.** The SQL filters, the evaluator and the SMT encoding are all
   generated from the same Policy IR. There is no second hand-written policy.
2. **Differential testing.** On generated instances, three answers must agree:
   the evaluator, the SQL filter executed on SQLite and Postgres, and the
   solver evaluating the encoding on that fully specified instance.
3. **Two solvers.** Proofs can be run on Z3 and cvc5; disagreement is an error.
4. **Stated assumptions.** Anything outside the proof is listed in every
   report: policy functions, raw SQL views, hand-edited migrations, `json`
   fields read by rules (not allowed in P0).

Later: proof certificates from cvc5 checked independently, and a
machine-checked model of the Policy IR in Lean, as Cedar has done.

---

## 2. Input

Everything an agent writes is [Cedar](https://www.cedarpolicy.com/): the
models are a Cedar schema, the access rules are Cedar policies, and the
properties are Cedar policies tagged with what must hold. Proton adds a few
annotations for storage and generates the rest (actions, roles, the tenant
column). Policies are validated by Cedar's strict validator and must stay in
a fragment that is decidable and always lowerable to SQL (§5, §9.1). Only the
test fixtures are TOML, because they are data, not rules.

```text
schema/*.cedarschema  models, tenant, roles
schema/*.cedar        access policies
access.props.cedar    properties to prove
access.tests.toml     fixtures and expected decisions
```

### 2.1 Schema

```cedar
// schema/app.cedarschema
@tenant                                // the tenant boundary
entity Workspace {
  name: String,
  @includes("editor") admin: Role,    // roles: Role attributes of the tenant,
  @includes("viewer") editor: Role,   // @includes nests them (cycles rejected)
  viewer: Role,
  finance: Role,
};

entity User {                          // built-in: declaring attributes extends it
  title?: String,
  manager?: User,
};

entity Status enum ["draft", "active", "archived"];

@indexes("workspace, status")
entity Project in [Workspace] {        // `in [Workspace]`: lives inside the tenant
  @length("1,120") name: String,
  owner: User,                                   // to-one
  @through("ProjectMember") members: Set<User>,  // many-to-many
  @default("draft") status: Status,              // enum
  @type("money") budget?: Long,                  // storage type refines Long
  @type("json") meta: String,
};
```

| Annotation | On | Meaning |
|---|---|---|
| `@tenant` | entity | the tenant model; its `Role` attributes are the roles |
| `@includes("a, b")` | role attribute | this role includes roles `a` and `b` |
| `@creator` | role attribute | on Atom, who starts a tenant gets this role; else the one that no other includes |
| `@keep_one` | role attribute | on Atom, a tenant never loses its last active member with this role |
| `@table("...")`, `@indexes("a; b, c")` | entity | table name, indexes (`;` between indexes) |
| `@unique("a, b; c, d")` | entity | records unique by these fields together, within the tenant (`;` between sets) |
| `@check("a < b && c > 0")` | entity | a table constraint: number fields against each other or a number, joined by `&&` |
| `@no_overlap("a, start, end unless gone")` | entity | no two records with the same `a` meet in time: an exclusion constraint on PostgreSQL, triggers on SQLite; writers of the same `a` queue before they write |
| `@search("tags.name, ...")` | entity | a list's search also looks in this text of related records, the ones the caller may read |
| `@skip_<property>("reason")` | entity | switch a built-in property off for this model |
| `@type("...")` | `Long`: `int`, `bigint`, `money`, `timestamp`, `date`, `duration`; `String`: `text`, `uuid`, `json` | storage type |
| `@length("min,max")`, `@default("...")`, `@unique`, `@column("...")` | attribute | constraints and names |
| `@through("Model")` | `Set<T>` attribute | the join model; without it one is generated |
| `@created`, `@updated` | `Long` attribute | a time the runtime sets when the record is made, or each time it is written, in Unix seconds; a client may not give one, so rules can trust it |
| `@once` | optional attribute | filled once: the statement that fills it needs it empty |
| `@revision` | `Long` attribute | counts the writes to the record; each write compares the one its caller read, in the statement itself, and adds 1 |
| `@on_delete("cascade")` | reference attribute | deleted with the record it references; not to a soft-deleted model, nor on a principal, the tenant or a built-in |
| `@reverse("field")` | `Set<T>` attribute | the records of `T` whose `field` references this one; no column, followed by list filters |

Not accepted, with a hint: `action` declarations (actions are generated),
namespaces and common types (for now), record attributes, sets of primitive
values, and the `decimal`, `datetime`, `duration` and `ipaddr` extension types
(use `Long` with `@type`).

```cedar
// schema/access.cedar
permit (principal, action == Action::"read", resource is Project)
when {
  resource.members.contains(principal) ||
  principal in resource.workspace.viewer
};

permit (principal, action == Action::"create", resource is Project)
when { principal in resource.workspace.editor };

permit (principal, action in [Action::"update", Action::"delete"], resource is Project)
when { resource.owner == principal || principal in resource.workspace.editor };

forbid (principal, action == Action::"delete", resource is Project)   // deny wins
when { resource.status == Status::"archived" };

permit (principal, action == Action::"read.budget", resource is Project)
when { principal in resource.workspace.finance };

permit (principal, action == Action::"update.owner", resource is Project)
when { resource.owner == principal };

forbid (principal, action == Action::"update", resource is Project)
when { resource has budget && resource.budget > 100000 }
unless { principal in resource.workspace.admin };
```

Every policy names its model with `resource is M`; an action without a
policy is denied. `read.<field>` and `update.<field>` are field actions: the
runtime asks for the record action first, then the field action when the
field has policies. `principal` may be scoped with `is` (`principal is
Device`); other conditions go in `when` and `unless`.

### 2.2 Built-in models (prelude)

Shipped inside Proton. A built-in is part of a schema only when the schema
uses it: the tenant names it, an attribute references it, or the schema
declares it (bare, to use it; with attributes, to extend it).

| Model | Role | Core fields |
|---|---|---|
| `User` | Principal of kind `user` | `email` (unique), `name`, `status` |
| `Device` | Principal of kind `device` | `name`, `serial` (unique per tenant), `status`, `product: Product?` |
| `Product` | What a device is an instance of, or what the tenant offers | `name`, `sku` (unique per tenant) |
| `Membership` | A principal's place in a tenant, and the source of roles | `principal: User \| Device`, `tenant`, `roles: role[]`, `status` |

Users and devices share one principal identity, as in Atom's entity model, so a
policy's `principal` can be either, and `principal is Device` tells them apart.
`Membership` is included automatically whenever the schema declares both a
tenant and roles, because roles are defined by it (section 4).

### 2.3 Properties to prove

```cedar
// access.props.cedar
@never("viewers never delete projects")
@as("viewer")                          // a role, or "member" for no role
permit (principal, action == Action::"delete", resource is Project);

@always("only finance sees budgets")   // allowed ⇒ the `when` condition holds
permit (principal, action == Action::"read.budget", resource is Project)
when { principal in resource.workspace.finance };
```

A property is a `permit` policy that describes requests. `@never`: no
allowed request matches it. `@always`: every allowed request on its action
meets its condition. It is validated by Cedar against the same schema as the
policies. Equivalence of two formulations (`@equivalent`) is planned with
Cedar's own analyser (§9.1).

### 2.4 Concrete cases

Still supported for readable examples, and every counterexample can be saved
as one.

```toml
# access.tests.toml
[[principal]]
name  = "dana"
roles = ["viewer"]

[[record.Project]]
id      = "p1"
owner   = "erin"
members = ["dana"]
status  = "active"

[[case]]
as     = "dana"
can    = ["read Project p1"]
cannot = ["update Project p1", "read Project.budget p1"]
```

---

## 3. Requirements

Priority: **P0** first usable version, **P1** next, **P2** later.

### 3.1 Formal verification (the core)

| ID | Requirement | P |
|---|---|---|
| V1 | Encode the Policy IR and the Schema IR facts it depends on (types, relations, tenant paths, role inheritance, membership) as SMT-LIB 2 in a decidable fragment (section 5) | P0 |
| V2 | `prove`: check every property in `access.props.cedar` and every built-in property; result per property is proved, refuted or unknown, with solver, time and assumptions | P0 |
| V3 | Counterexamples are decoded into a caller, records, field values and an action in the project's own terms, replayed through the evaluator, and can be saved to `access.tests.toml` with one command | P0 |
| V4 | Built-in properties, proved for every schema with no setup: **no self-granted access**, **writes imply reads**, **field rules hold** for every action that returns or changes the field, **no dead rules**, **no shadowed rules** (section 4.4) | P0 (first four), P1 (last two) |
| V5 | **Semantic diff** between two rule sets: for each action and field, is `new ∧ ¬old` satisfiable (access gained) or `old ∧ ¬new` (lost)? Each gain is reported with its condition and an example. Exit code fails when access widens without approval | P0 |
| V6 | Approvals: a committed `access.approved.cedar` lists accepted widenings by property-level description; the diff passes when every gain is covered | P1 |
| V7 | Timeouts are configurable per property; unknown is never success | P0 |
| V8 | Run the same query on Z3 and cvc5 and fail on disagreement (`--cross-check`) | P1 |
| V9 | Differential testing harness: evaluator, SQL (SQLite and Postgres) and solver agree on generated instances; runs in CI on every change to Proton | P0 |
| V10 | Schema-level verification by exact graph algorithms: every tenant-scoped model reaches the tenant by exactly one path; no reference crosses tenants (enforced in SQL with composite foreign keys on `(tenant_id, id)`); role inheritance has no cycles; relation inverses are consistent | P0 |
| V11 | Migration safety: prove that a migration cannot lose data or widen access (dropping a column, narrowing a type, relaxing a constraint) or require an explicit flag | P1 |
| V12 | Proof certificates from cvc5 checked by an independent checker; Lean model of the Policy IR semantics | P2 |

### 3.2 Schema compiler

| ID | Requirement | P |
|---|---|---|
| S1 | Read every `*.cedarschema` and `*.cedar` under `schema/` as one schema; file order does not matter | P0 |
| S2 | Cedar types (`String`, `Long`, `Bool`, entities, `Set<Entity>`, enum entity types, optional attributes) with storage annotations (`@type`, `@default`, `@length`, `@unique`, `@column`, `@through`, `@on_delete`; later `@range`) | P0 |
| S3 | Scalar types: `text`, `int`, `bigint`, `bool`, `money` (integer minor units), `decimal(p,s)`, `uuid`, `timestamp`, `date`, `duration`, `json`, `enum` | P0 |
| S4 | Relations: to-one becomes a foreign key; `X[]` with `through` uses that join model; `X[]` without `through` gets a generated join table; inverses are inferred and named | P0 |
| S5 | Prelude (User, Device, Product, Membership) included on use; declaring a built-in with attributes merges fields; a project model may replace a built-in if it satisfies the built-in's contract | P0 |
| S6 | Tenant propagation: every model with a path to the tenant gets a required tenant column; models without one are global, and the compiler lists them | P0 |
| S7 | Names: snake_case by default; `@table`, `@column`, `@indexes`, `@unique` overridable | P0 |
| S8 | Diagnostics: file, line, column, stable error code, all errors in one run, "did you mean" hints, `--json` for agents | P0 |
| S9 | Deterministic output: same input, byte-identical IR, SQL, SMT and reports | P0 |
| S10 | Schema IR serialisable to JSON and versioned; the only input to every generator | P0 |
| S11 | 200 models compile in under 100 ms; built-in proofs for 200 models in under 10 s | P1 |
| S12 | Introspect an existing database into a Cedar schema | P2 |

### 3.3 Policy language and engine

| ID | Requirement | P |
|---|---|---|
| P1 | Extend the project's Cedar schema with the generated parts (actions, roles, tenant references) and validate every policy with Cedar's strict validator: `principal`, `resource` and its fields, to-one paths (`resource.project.workspace`), `context.now`, roles as `principal in resource.<tenant>.<role>`, literals | P0 |
| P2 | Accept only the fragment of section 5: comparisons, `&& \|\| !`, if-then-else, `.contains` on a relation or literal set, to-one paths, `has`, `principal in` a role or relation, `principal is`, `context.now` with integer arithmetic, the clock (`context.weekday`, `hour`, `minute`). Anything else is a compile error naming the construct | P0 |
| P3 | Lower each rule to the Policy IR (section 6.3) | P0 |
| P4 | Semantics of section 4: missing rule denies, deny wins, tenant guard always added, unknown names are errors | P0 |
| P5 | Partial evaluation with the caller's roles known: role tests fold and the predicate simplifies before SQL is written | P0 |
| P6 | Lower to SQL predicates per dialect: membership becomes `EXISTS`, paths become joins or subqueries, `now` becomes a bound parameter | P0 |
| P7 | Evaluator with explain traces: rule, sub-expression values, decision | P0 |
| P8 | Field rules: read rules decide projection (null with a reason); update rules reject patches touching the field | P0 |
| P9 | Create rules see the new record; update rules see the stored row and `new.` for proposed values | P1 |
| P10 | Statements per action and role: `SELECT` for list and get, `UPDATE ... WHERE <rule> RETURNING`, `DELETE ... WHERE <rule>`, guarded `INSERT` | P0 |
| P11 | Agents as callers: `acts_for` a principal, capped by a role; allowed only if both the principal and the cap role are allowed | P1 |
| P12 | Presets (`owner_only`, `tenant_members`, `public_read`) that expand into ordinary rules, then are proved like any other | P1 |
| P13 | Quantifiers over to-many relations (`members.exists(m, ...)`, `all(...)`) | P2 |
| P14 | Temporal conditions: validity windows (`valid_from`, `valid_until`); recurring windows (`context.weekday`, `hour`, `minute` in the tenant's `time_zone`: done); durations relative to record timestamps (`now < created + 1800`, with `@created` and `@updated` times the runtime sets: done) | P2 |
| P15 | Policy functions: named, typed predicates outside Cedar, treated as uninterpreted in proofs and listed as assumptions | P2 |

### 3.4 Check and inspect

| ID | Requirement | P |
|---|---|---|
| C1 | `check`: run concrete cases through the evaluator, and through SQL when a sandbox is open | P0 |
| C2 | `explain --as <principal> <action> <Model> [id]`: decision with trace | P0 |
| C3 | `matrix`: role × (action, field action), each cell *always*, *never* or *if &lt;condition&gt;*, where always and never are proved, not sampled | P0 |
| C4 | `suggest`: draft rules from the schema's shape, written with `draft = true`, excluded from builds until proved and reviewed | P2 |

### 3.5 SQL and migrations

| ID | Requirement | P |
|---|---|---|
| D1 | DDL for Postgres and SQLite from the same IR, including composite tenant foreign keys | P0 |
| D2 | Bound parameters only; identifiers always quoted | P0 |
| D3 | Forward-only migration files from IR-to-IR diff, checked by V11 | P1 |
| D4 | GraphQL SDL and TypeScript types from the IR, for inspection | P2 |
| D5 | List queries: readable records only, fields with read rules hidden where unreadable, filters and sorts only on readable values, keyset paging, joins under the joined model's rule; checked against the evaluator (done) | P0 |
| D6 | Index advice from the rules, written back as `@indexes`; `EXPLAIN` of the list queries on a connected database (done) | P1 |
| D7 | Postgres row-level security from the rules: policies per table and action, field rules as a trigger and a view, membership and roles read by the database; checked against the evaluator on a real server (done) | P1 |
| D8 | `@materialize`: an access table per model kept by triggers, its list query one lookup; checked against the evaluator (done) | P1 |
| D9 | Drift: the migration files, however edited, still give the tables Cedar describes (columns, types, NULL, defaults, foreign keys, unique and check constraints; indexes and extra nullable columns free), each difference traced to its migration (done) | P0 |

### 3.6 Database sandbox

| ID | Requirement | P |
|---|---|---|
| B1 | Apply generated DDL to in-memory SQLite | P0 |
| B2 | Apply to Postgres by connection URL, or to an embedded Postgres started on demand | P0 (URL), P1 (embedded) |
| B3 | Seed from fixtures, from saved counterexamples, or from generated rows | P0 / P1 |
| B4 | "Run as": choose a principal, run list, get, update or delete through generated SQL; show SQL, parameters, rows returned and rows hidden | P0 |
| B5 | Parity on real data: for every row, the evaluator agrees with SQL | P1 |

### 3.7 Studio

| ID | Requirement | P |
|---|---|---|
| U1 | **Data model diagram**: models with fields, relations with cardinality, the tenant boundary as a region, global models outside it, built-ins styled apart, a proof status badge per model | P0 |
| U2 | **Source**: Cedar editor (schema, policies, properties) with live diagnostics | P0 |
| U3 | **Proofs**: every property with proved, refuted or unknown, solver and time; a refuted property shows its counterexample **on the diagram** (caller, records and the path that grants access highlighted); "save as test case" | P0 |
| U4 | **Semantic diff**: gains and losses per role, action and field against a chosen base (git ref or snapshot), with conditions and examples | P0 |
| U5 | **Generated**: Schema IR, DDL per dialect, migration preview, Policy IR, folded SQL per action and role, SMT-LIB per property | P0 |
| U6 | **Matrix** and **explain playground** (principal, roles, agent cap, action, record; decision as a tree of sub-expression values) | P0 |
| U7 | **Sandbox** panel: SQLite or Postgres, apply, seed, run as, parity status | P0 / P1 |
| U8 | Live update when files change on disk, whether a person or an agent edited them | P0 |
| U9 | A desktop app (done: `apps/desktop`, Tauri, on `proton-server`; `atom serve` opens the same pages in a browser on this machine) | P0 |
| U10 | Browser-only playground: compiler, solver and both databases running client-side | P2 |

### 3.8 Interfaces for agents and tools

| ID | Requirement | P |
|---|---|---|
| A1 | CLI: `atom check \| build \| sql \| migrate \| access {prove, diff, explain, check, matrix, suggest} \| sandbox \| studio`, all with `--json` | P0 |
| A2 | One typed command API shared by CLI, HTTP, desktop and WASM | P0 |
| A3 | MCP server (`atom mcp`, stdio): `check`, `prove`, `diff`, `matrix`, `explain`, `test`, `list`, `advise`, `migrate`, `rls`, `materialize`, `cedar` (done); `suggest` later | P1 |
| A4 | Exit codes for CI: refuted, unknown, unapproved widening and compile errors each fail distinctly | P0 |

---

## 4. Semantics

Everything Proton proves is about this definition. The evaluator, the SQL
lowering and the SMT encoding each implement it.

### 4.1 Domain

- **Principals** `P`: each has a `kind` (`user`, `device`; later `service`,
  `agent`) and the fields of its User or Device record.
- **Records** of each model `M`: field values, to-one references, to-many
  relation sets, and, for tenant-scoped models, `tenant(r)`.
- **Memberships**: `roles(p, t)`, the set of roles principal `p` holds in
  tenant `t`, closed under `@includes`.
- **Time**: `now`, an integer number of seconds; durations are integers.
- **Clock**: `weekday` (1–7, Monday first), `hour` (0–23) and `minute`
  (0–59), the calendar at `now` in the tenant's `time_zone` (UTC without
  one). The runtime works them out with the time zone database and passes
  them like `now`: SQL binds them (`:clock_hour`), row-level security reads
  the zone from the tenant's record (`proton_clock_hour()`), and the proofs
  take each as an integer in its range, free of `now`, so a property that
  holds is proved for any time zone and any date. A counterexample shows
  the day and time it needs.
  A record's `@created` and `@updated` fields are times the runtime sets,
  so `now < r.created + 1800` holds only within 30 minutes of its making.

### 4.2 Decisions

For principal `p`, action `a` on record `r` of model `M`:

```
p in r.tenant.ρ   ≡ ρ ∈ roles(p, tenant(r))                  (closed under includes)
guard(p, r)       ≡ M is global  ∨  roles(p, tenant(r)) ≠ ∅  (p is a member of r's tenant)
allowed(p, a, r)  ≡ guard(p, r) ∧ allow_M,a(p, r) ∧ ¬deny_M,a(p, r)
allow_M,a         ≡ false when no rule is written
```

Field actions: `allowed(p, read f, r) ≡ allowed(p, read, r) ∧ allow_M,f.read(p, r)`,
and the same for update, which also requires `allowed(p, update, r)`.

Agents (P1): `allowed(agent, a, r) ≡ allowed(acts_for, a, r) ∧ allowed_cap(a, r)`,
where `allowed_cap` evaluates the rule with `roles = {cap}`.

### 4.3 Writes

`update` with patch `Δ` is allowed when `allowed(p, update, r)` holds, every
touched field's update rule holds, and (P1) the update rule holds for
`r ⊕ Δ` when it uses `new.`. `create` evaluates the rule on the new record.

### 4.4 Built-in properties

| Property | Formula (must be valid) |
|---|---|
| No self-granted access | `∀p, r, f, v. allowed(p, update f, r) ⇒ ∀a. allowed(p, a, r[f ↦ v]) ⇒ allowed(p, a, r)`: writing a field never gives the writer an action they did not already have |
| Not open to members | for update, delete and the app's own actions: `∃p, r. member(p) ∧ roles(p) = ∅ ∧ grants(p) = ∅ ∧ ¬allowed(p, a, r)` |
| Writes imply reads | `∀p, r. allowed(p, update, r) ∨ allowed(p, delete, r) ⇒ allowed(p, read, r)` |
| Field rules hold | for each field rule, every generated statement that returns or changes the field is guarded by it (checked on the statement IR), and relation loads apply the target model's rules |
| No dead rules | each allow and deny is satisfiable: `∃p, r. allow_M,a(p, r)` |
| No hidden reads | `∀p, r, f, v. ¬allowed(p, read f, r) ∧ ¬allowed(p, read f, r[f ↦ v]) ⇒ (allowed(p, read, r) ⇔ allowed(p, read, r[f ↦ v]))` for each field `f` with a read rule: a hidden field never decides whether its record can be read, so a list reveals nothing about it |
| No shadowed rules | no disjunct of a rule is implied by the others, and no deny is implied by the absence of allow |

Each can be turned off per model with a written reason, which then appears in
every report as an assumption.

### 4.5 Semantic diff

For old rules `A` and new rules `B`, per model, action and field:

```
gained ≡ ∃p, r. allowed_B(p, a, r) ∧ ¬allowed_A(p, a, r)
lost   ≡ ∃p, r. allowed_A(p, a, r) ∧ ¬allowed_B(p, a, r)
```

A satisfiable `gained` is reported with a simplified condition (the folded
difference per role) and a concrete example from the model.

---

## 5. The decidable fragment and its encoding

### 5.1 Fragment (P0)

Quantifier-free formulas over:

- **uninterpreted sorts** for principals and each model's records;
- **functions** for fields and to-one references (`owner: Project → Principal`);
- **predicates** for to-many relations (`member: Project × Principal → Bool`)
  and for roles (`role: Principal × Tenant × Role → Bool`), with inheritance as
  ground axioms;
- **finite datatypes** for enums, roles and principal kinds;
- **linear integer arithmetic** for `int`, `money`, `timestamp`, `duration`;
- **strings** with equality and literal comparison only.

Every property in section 4.4 negates to an existential formula in this
fragment (QF_UFDTLIA plus string equality), which is decidable; solvers return
an answer, and a model when satisfiable.

### 5.2 Extensions and how they stay decidable

| Extension | Encoding | Status |
|---|---|---|
| To-many quantifiers (P13) | Bounded quantification over relation members; for proofs, a small-model bound derived from the formula, so every counterexample stays finite | P2 |
| Temporal conditions (P14) | Validity windows are linear constraints on `now`; recurring windows reduce `now` to day-of-week and minute-of-day with modular arithmetic over fixed time zones | P2 |
| Policy functions (P15) | Uninterpreted predicates; proofs hold for every possible implementation, refutations are flagged as possibly spurious | P2 |

### 5.3 Encoding example

The rule `update = 'resource.owner == principal || principal in resource.workspace.editor'` on `Project`:

```smt2
(declare-sort Principal 0)
(declare-sort Project 0)
(declare-sort Workspace 0)
(declare-datatypes ((Role 0)) (((admin) (editor) (viewer) (finance))))
(declare-fun owner (Project) Principal)
(declare-fun tenant (Project) Workspace)
(declare-fun role (Principal Workspace Role) Bool)
(assert (forall ((p Principal) (w Workspace))
  (=> (role p w admin) (role p w editor))))         ; ground-instantiated per term

(define-fun allow_update ((p Principal) (r Project)) Bool
  (or (= p (owner r)) (role p (tenant r) editor)))
```

The `forall` above is instantiated over the finite set of terms in each query,
so the query itself stays quantifier-free.

---

## 6. Architecture

### 6.1 Shape

```
 schema/*.cedarschema  schema/*.cedar  access.props.cedar  access.tests.toml
        │
 ┌──────▼──────────────────────────────────────────────────────────────────────┐
 │ core (pure: no I/O; builds natively and to wasm)                            │
 │                                                                             │
 │ syntax ─► schema ─► Schema IR ─┬─► sql:    DDL, statements, migrations      │
 │ Cedar       resolve, prelude,  ├─► policy: Cedar ─► Policy IR               │
 │             tenant, V10 graph  │            ├─ fold ─► lower ─► SQL filter   │
 │             checks             │            └─ evaluate ─► decision + trace  │
 │                                └─► verify: Policy IR + facts ─► SMT-LIB      │
 │                                             properties, built-ins, diff,    │
 │                                             counterexample decoding         │
 │                                     check:  cases, matrix, suggest          │
 └──────────────────────────┬──────────────────────────────────────────────────┘
                            │ Engine API (typed commands; JSON)
     ┌──────────┬───────────┴──────┬────────────────┬──────────────┐
     ▼          ▼                  ▼                ▼              ▼
    CLI     HTTP + WebSocket    Desktop (Tauri)     WASM          MCP
            server on 127.0.0.1, runs the server  (playground)
            file watch           in process
     │          │                  │
     └──────────┴─ host: solver processes (Z3, cvc5), sandbox databases, files
```

Three rules:

1. **The core is pure.** It turns text and IR into IR, SQL, SMT-LIB text and
   reports. Running solvers and databases is the host's job, behind traits. The
   same core therefore runs in the CLI, the server, the desktop app and the
   browser.
2. **One Policy IR.** The SQL lowering, the evaluator and the SMT encoding are
   three backends of the same IR, tested against each other.
3. **One Engine API.** Every surface calls the same typed commands, so Studio,
   the CLI, CI and agents see the same results.

### 6.2 Crates

Inside Atom, Proton is **one crate**, `proton`, with these as its modules;
only the solver backend (`proton-z3`) and the CLI and Studio server stay
separate, so the kernel itself has no I/O and builds to WebAssembly. The table
is the module split; the prototype already follows it inside `proton-core`.

| Crate | Role | Depends on |
|---|---|---|
| `proton-syntax` | Cedar schema and policies to the raw model table, with positions | `cedar-policy` |
| `proton-diag` | Diagnostics: codes, spans, text and JSON rendering | `miette` |
| `proton-schema` | Prelude, `extend` merge, resolution, relations, tenant propagation, graph checks (V10) → Schema IR | syntax, diag |
| `proton-policy` | Cedar schema and policy generation, validation and translation, Policy IR, folding, evaluator with traces, Cedar authorizer | schema, `cedar-policy` |
| `proton-sql` | `Dialect` trait (Postgres, SQLite): DDL, filters, statements, migration diff | schema, policy |
| `proton-verify` | SMT-LIB encoding, `Solver` trait, properties, built-ins, semantic diff, counterexample decoding and replay | schema, policy |
| `proton-check` | Concrete cases, matrix, suggest | policy, verify |
| `proton-engine` | The Engine API over the crates above | core crates |
| `proton-solver` | Native `Solver` implementations: Z3 and cvc5 as processes | verify, `easy-smt` |
| `proton-sandbox` | sqlx connections, apply, seed, run as, parity | engine, `sqlx` |
| `proton-host` | Files, watching, HTTP + WebSocket server, serves Studio | engine, solver, sandbox |
| `atom-cli` | The `atom` binary | engine, host |
| `proton-wasm` | Browser build of the engine (P2) | engine |
| `apps/desktop`, `apps/studio` | Atom Studio: React pages on `proton-server`, in a Tauri window | engine, solver, sandbox |

### 6.3 Core data structures

```rust
// Schema IR (simplified)
struct Schema   { version: u32, tenant: Option<ModelId>, roles: RoleGraph,
                  principals: Vec<ModelId>, models: Vec<Model> }
struct Model    { id: ModelId, name: String, table: String,
                  origin: Origin,                    // Prelude | Project | Extended
                  fields: Vec<Field>, relations: Vec<Relation>, indexes: Vec<Index>,
                  tenant_path: Option<Vec<RelationId>>, access: AccessRules, span: Span }
enum   Relation { ToOne { field, target, fk, on_delete },
                  Many  { field, target, through: ModelId, inverse: Option<RelationId> } }

// Policy IR: the fragment of section 5, nothing else
enum Pred {
    True, False,
    And(Vec<Pred>), Or(Vec<Pred>), Not(Box<Pred>),
    Cmp     { lhs: Term, op: CmpOp, rhs: Term },
    CallerIs(Path),          // owner == caller
    CallerIn(Path),          // caller in members
    HasRole(RoleId),
    InList  { term: Term, values: Vec<Value> },
    IsSet(Path),
}
enum Term { Field(Path), New(Path), Caller(CallerAttr), Lit(Value), Now,
            Add(Box<Term>, Box<Term>) }              // linear only

struct Rule { allow: Option<Pred>, deny: Option<Pred>, source: Span, draft: bool }

// Verification
struct Property  { name: String, kind: PropKind, scope: Scope, timeout_ms: u32 }
enum   Outcome   { Proved { solver, ms }, Refuted { cex: Counterexample },
                   Unknown { reason } }
struct Counterexample { caller: PrincipalInstance, records: Vec<RecordInstance>,
                        action: Action, now: i64, replay: Trace }
```

### 6.4 Engine API

```
Compile        { files }                          → { ir, diagnostics }
GenerateSql    { dialect }                        → { ddl, statements }
Prove          { properties?, builtins, solver }  → { outcomes, assumptions }
DiffAccess     { base, head }                     → { gained, lost, unapproved }
Explain        { principal, action, model, record } → { decision, trace }
RunCases       { }                                → { results }
Matrix         { }                                → { cells }
SmtFor         { property }                       → { smt2 }
MigrationDiff  { from, to, dialect }              → { steps, risks }
Sandbox*       (host) Open, Apply, Seed, RunAs, Parity
Watch          (host) stream of { changed, compile, prove }
```

Types are defined once in Rust and exported to TypeScript.

### 6.5 Assurance in the build

- **Golden tests** (`insta`) for IR, DDL, Policy IR, folded SQL and SMT-LIB of
  every example schema.
- **Differential tests** (`proptest`, V9): random rules in the fragment, random
  instances; evaluator, SQLite, Postgres and solver must agree.
- **Mutation tests** of the examples: flipping an operator or dropping a
  disjunct must make some built-in or declared property fail, which checks that
  the properties have teeth.
- **Fail closed** everywhere: unknown names, unsupported constructs and solver
  errors stop the build.

---

## 7. Technology

### 7.1 Rust

| Need | Choice | Why |
|---|---|---|
| Source format | `cedar-policy` (`SchemaFragment`, `PolicySet`) | One language for models, policies and properties; annotations carry storage details; error positions from Cedar's parser |
| Diagnostics | `miette` | Codes, spans and help; terminal and JSON output |
| Rules | `cedar-policy` 4.15 | Parser, strict validator and authorizer of a language with a Lean-verified model; Proton translates validated policies into its Policy IR for SQL and proofs (§9.1) |
| SMT encoding | SMT-LIB 2 text generated in the core | Solver-independent, readable, testable as golden files, works in wasm |
| Running solvers | `easy-smt` to drive **Z3** and **cvc5** as processes; `z3` crate (0.25) as an optional in-process backend | Processes keep the core pure and allow two solvers; cvc5 also produces proofs (V12) |
| SQL text | Own `Dialect` printer | Lowering is specific; parameters and quoting under our control |
| Databases | `sqlx` (SQLite, Postgres); `postgresql_embedded` 0.22 for the embedded server | Same stack as Atom |
| Server | `axum`, `tokio`, `tower-http`, `notify` | HTTP, WebSocket, static Studio, file watching |
| CLI | `clap` | |
| Shared types | Rust types, used in process by Studio and served as JSON to agents | One definition, no generated client |
| Tests | `insta`, `proptest` | Golden outputs, differential and mutation testing |

Z3 and cvc5 are external binaries for development and CI. Studio's desktop
build can bundle them; the browser playground can use Z3's WASM build.

### 7.2 Studio: a desktop app

| Need | Choice |
|---|---|
| App framework | **Tauri** around React pages (Vite) that share `packages/` with Atom's console; `proton-server` runs in process and serves them |
| Desktop | Linux (Wayland and X11), macOS, Windows; one binary, `atom-studio` |
| Data model diagram | a canvas drawn by the app: a layered layout (longest-path ranks, barycenter ordering), boxes that can be dragged, edges per reference |
| Editors | CodeMirror: Cedar sources, migrations, queries |
| Agent terminal | a pseudo-terminal in `proton-server`, drawn by xterm.js over a WebSocket |
| Databases | SQLite (`rusqlite`) and Postgres (`postgres`) in process |
| Browser playground (P2) | `proton-wasm`, Z3 WASM, **sqlite-wasm** and **PGlite** (Postgres in WASM) |

The earlier web UI (Svelte in a Tauri window) is kept on the `tauri` branch.

### 7.3 Repository layout

```
proton/
  Cargo.toml               workspace
  crates/
    syntax/ diag/ schema/ policy/ sql/ verify/ check/ engine/
    solver/ sandbox/ host/ cli/ wasm/
  apps/
    studio/                Atom Studio's pages (React)
    desktop/               Atom Studio's window (Tauri)
  prelude/                 User, Device, Product, Membership
  examples/
    projects/              Workspace / Project from the brief
    clinic/                Clinic / Appointment from the brief
    fleet/                 Devices and products across tenants
  docs/design.md
```

---

## 8. Delivery plan

Each milestone ends with something runnable. Commits stay under 300 changed
lines, excluding tests.

| Milestone | Delivers | Done when |
|---|---|---|
| M0 Skeleton | Workspace, crates, CI (fmt, clippy, tests, Z3 and cvc5 installed), examples | CI green |
| M1 Schema | S1–S10, V10, D1–D2; `atom check`, `build`, `sql` | Three examples compile; DDL applies on SQLite and Postgres; golden tests |
| M2 Policy | P1–P8, P10; evaluator; `access explain` | Explain traces match the brief's examples |
| M3 Prove | V1–V5, V7, V9 with the first four built-ins; `access prove`, `access diff` | The brief's self-granted `owner` counterexample is found, decoded and fixed; diff lists the brief's member-delete widening |
| M4 Check | C1–C3, V3 save-as-case, V4 remaining built-ins, mutation tests | Every mutated example is caught |
| M5 Studio v1 | Host server; U1–U6, U8 in the desktop app | Editing Cedar on disk updates the diagram, proofs and diff live |
| M6 Sandbox | B1–B4, U7, then B5 | "Run as" a counterexample's caller returns exactly the rows the proof predicts |
| M7 Desktop and more | Desktop app (U9), V6, V8, V11, D3, P9, P11, P12, A3 | Desktop builds on three platforms; cross-checked proofs in CI |
| M8 Later | P13, P14, P15, C4, V12, U10 | |

---

## 9. Prototype (first iteration)

The first build trades breadth for an end-to-end loop: Cedar in, proofs and
counterexamples out, visible in Studio. Later milestones split and harden it.

**Layout.** Three crates instead of thirteen, split along the same seams later:

| Crate | Contains |
|---|---|
| `proton-core` | diagnostics, Cedar front end (schema and policy files), resolver, prelude, Cedar generation, validation and translation, Policy IR, evaluator, Cedar authorizer, SQL generator, SMT encoder, properties, diff, matrix, cases. Pure: takes sources, returns results; a `Solver` trait abstracts the solver |
| `proton-z3` | `Solver` implemented with the `z3` crate, linked to the system libz3; the `bundled` feature compiles Z3 in for a binary that needs no install |
| `atom-cli` | `atom` binary: `check`, `sql`, `list`, `advise`, `rls`, `materialize`, `migrate`, `prove`, `diff`, `matrix`, `explain`, `test`, `cedar`, `mcp`; the SQLite and Postgres sandboxes |
| `apps/studio`, `apps/desktop` | Atom Studio (React pages in a Tauri window): the views, the model graph, the agent terminal, the database panel |

**Encoding choices.** Every entity is an integer id; every field read along a
path becomes its own constant (`r.owner`, `r.owner.kind`), and congruence is
added explicitly (`r = s ⇒ r.f = s.f`, Ackermann's reduction). Text is coded as
integers with one code per literal, which is exact because rules may only test
text for equality. The result is quantifier-free linear integer arithmetic with
booleans, and every model value maps directly back to a field of a record,
which is what makes counterexamples readable.

**Semantics fixed for the prototype.**

- Cedar's validator rejects reading an optional field without `has` first, so
  validated rules never read an unset field. The IR keeps its rule that such a
  comparison is `false`, and SQL lowering adds `IS NOT NULL` guards, so `NOT`
  behaves the same in the database, the evaluator, the solver and Cedar.
- Membership in the tenant is the guard; roles imply membership; a member may
  hold no roles.
- `@as("viewer")` in properties and the matrix means *exactly* the roles implied
  by `viewer`, so an admin (who includes viewer) does not refute "viewers never
  delete".
- **No self-granted access** is checked as: a caller allowed to update field
  `f` of record `r` must not, by writing any value to `f`, gain an action on `r`
  under any subset of their current roles. This catches "editor sets owner to
  self, keeps update after losing editor" and "editor adds self to members".
- The built-in `Membership` is the tenant membership. Project join models need
  their own names (`@through("ProjectMember")`); a missing `through` model is
  generated.
- `principal` is compared and tested with `is`; attributes of the caller's
  User or Device record come later.
- `resource` alone is the record itself, so a device can be allowed to read
  its own row: `principal == resource`.

**Deviations from §7, to revisit.** Role inheritance in `atom diff` uses
the new version's `@includes` for both sides. The resolver still works on an
internal table (the former TOML shape): `cedar_src` reads the Cedar schema's
JSON form, annotations included, into it, and the built-in models are kept
in that form.

**Desktop app.** Studio is React pages, `apps/studio`, in a Tauri window,
`apps/desktop`; `proton-server` reads the project with Proton's crates in process and reloads
when any file in the folder changes. `make install` puts `atom` and
`atom-studio` in `~/.local/bin` and the coding agents' plugin in
`~/.local/share/proton/plugin`. Panels (Source, the model graph, the
current view, the agent) resize and swap from the lines between them; the
outer ones fold from the window's corners. The graph edits the model:
adding, changing, dropping or making optional a field, adding or removing a
model, each rewriting only that declaration in its `.cedarschema` file. The
agent pane runs the developer's installed Claude Code or Codex in a
pseudo-terminal (`alacritty_terminal`, drawn by the app) in the project
folder, with Proton's MCP server passed for that run only: Claude Code gets
the repository's plugin (`--plugin-dir`), Codex gets `-c mcp_servers...`;
the MCP server is the app's own binary (`atom-studio mcp <dir>`). While
the agent runs, the source editor is read-only. Every request Studio hands
the agent starts with a brief on the project (files, data model, rules,
database in use). Opening another folder is still on the `tauri` branch.

**Postgres sandbox.** `atom test --pg` creates the generated Postgres
tables in a fresh schema, loads the fixtures and runs every case through the
generated filter with typed parameters (`$1::bigint`), as an application
would. The server is `--pg-url`, or a `postgres:18.4-alpine` container that
Proton starts with Docker and keeps for the next run (`proton-postgres-18`).
SQLite stays embedded (in memory, `--sql`). On Postgres the test also
applies the row-level security script and runs the cases and a sweep of
every caller of the cases over every record (read, update, delete) as an
application role, and builds the access tables of `@materialize` models;
each is compared with the evaluator.

**Lists, indexes and the database.** A list query (`proton_core::list`) is
the read filter plus columns: a field with a read rule of its own is
`CASE WHEN <its rule> THEN col END`, a filter on it is guarded by its rule,
a sort orders by the guarded value with unreadable values last, a join is
a `LEFT JOIN` whose condition carries the joined model's read filter, and
pages follow a keyset cursor. The records are found from what the caller
holds (`list::Strategy::Candidates`): each part of the folded read rule
becomes a `SELECT` of ids from the caller's side (grants on the record or a
parent, with nested groups; a set a record or parent holds the caller in; a
column equal to the caller), a part that holds for the whole tenant becomes
a condition on the request alone that sends the list back to reading the
tenant in order, and the whole rule is checked again on what the `SELECT`s
find. A rule with a part that has no such start is checked on every record
in order (`Strategy::Plain`), as before. `atom fuzz` lists every model
both ways for each caller and tenant of random worlds, with page sizes,
sorts and filters, cursor by cursor, and compares rows and totals. The
SQLite sandbox lists every model for each
caller and tenant of the cases and compares records and hidden fields with
the evaluator. The `no_hidden_read` property covers what masking cannot: a
read rule that itself looks at a hidden field. `proton_core::advise` reads
the indexes off the rules (compared fields after the tenant column, both
columns of a join table a rule checks membership in, the caller's first when
lists use it); Studio writes them as
`@indexes` and runs `EXPLAIN` on a connected database.
`proton_core::rls` writes Postgres row-level security: a `SECURITY
DEFINER` check function per model and action (so lookups inside it are not
filtered again), a policy per table and action, field update rules as a
trigger, field read rules as a `security_invoker` view; membership and
roles come from the membership table, the application sets only the
caller and tenant. `proton_core::materialize` keeps, for `@materialize`
models, an access table filled by the read filter for every principal and
refreshed by triggers on the tables the rule reads (a full refresh; rules
reading `context.now` or the clock are refused).

**Migrations.** `atom migrate` writes the difference between the tables
of the last migration (`migrations/<dialect>/schema.json`) and the tables
the schema gives now as the next SQL file: new tables, columns and indexes
as statements, SQLite's table rebuilds marked `-- review:`, losses as comments. The files
are the developer's to edit; Proton records a checksum of what it wrote to
mark edited files, and the sandboxes create tables from the files when they
exist. Row filters are not migrations: they are generated from the Policy IR
and stay as proved. One folder per dialect for now; the design's single set
of files for SQLite and Postgres needs a dialect-neutral DDL. Because the
files are editable, `proton_engine::drift` checks them: the generated DDL and
the migrations are each run in a scratch database, read back from the
catalog (`proton_engine::catalog`) and compared under fixed rules, with each
difference attributed to the first migration of the run that has it; a
table or column no migration has yet is reported as pending.

**Not in the prototype:** cvc5, `new.`,
presets, agents as callers, quantifiers, temporal windows.

### 9.1 Cedar as the source language

Models, policies and properties are Cedar. Proton keeps its own Policy IR
because SQL and the proofs are generated from it. While an app runs, that SQL
decides; Cedar's authorizer is what tests and counterexamples compare it with.

```
app.cedarschema ─► Schema IR ─► effective Cedar schema ──┐
access.cedar ───────────────────────────────────────────┴─► Cedar validator (strict) ─► Cedar authorizer   the reference in tests
                                                                     │
                                                                     └─► translate ─► Policy IR ─► SQL filters, SMT proofs, evaluator traces
```

**What Proton adds to the project's schema** (the *effective* schema, shown
by `atom cedar`):

| Proton | Cedar |
|---|---|
| model | entity type as written; references are entities, `Set<T>` is a to-many relation, optional attributes are optional fields; enum entity types stay enums |
| role `ρ` in tenant `t` | entity `Role::"t/ρ"` and `entity Role in [Role]`; the tenant's `Role` attributes point at them; `@includes` nests the role entities; a caller's membership makes its roles the caller's parents; principals are `in [Role]` |
| implicit tenant reference | a model that reaches the tenant only through another model gets the tenant attribute too, so `resource.workspace` works everywhere |
| actions | `read`, `create`, `update`, `delete` for every model, and every `read.f` / `update.f` a policy names; `context.now`, `weekday`, `hour`, `minute: Long` |
| tenant isolation | **not a policy**: the record's tenant and the caller's membership are checked before Cedar runs, so no policy can remove it |
| built-in models | `User`, `Device`, `Product`, `Membership` with their fields |

Policy ids are `<file> policy <n>` (or the policy's `@id`), so Cedar's
decision reasons and every diagnostic point at the source. `atom cedar
[dir] --out dir` writes the effective `schema.cedarschema` and the
`policies.cedar` set for other Cedar tools.

**Two engines that must agree.** A validated policy is translated into the
Policy IR; anything outside the fragment (string functions, `like`, IP and
decimal extensions, attributes of the principal, entity literals other than
enum values) is a compile error. Agreement is checked three ways: every counterexample is
replayed through Cedar's authorizer as well as the evaluator; `atom test`
runs every case through Cedar, the evaluator and SQLite; and a test decides
every caller, record and action of the example fixtures with both.

**What Cedar's analyser (symcc) could add, and what it cannot.** symcc checks
implication, equivalence, always-allows, always-denies and never-errors per
request type, with a Lean proof for its model (not for the Rust code or the
solver interface). It needs cvc5 as an external process. It cannot state
no-self-grant (two states of a record and two role sets in one query) or
writes-imply-reads (two actions); those stay in Proton's encoding. Adding
symcc as a second prover for `diff` and `@never`/`@always` is the next step;
cvc5 is now installed for it.

**Limits of the mapping.** Cedar has no union types, so a `principal` field
(User or Device) is not readable in policies; use `User` or `Device`. A field
of the tenant cannot be named like a role. Role tests go through the tenant,
`principal in resource.<tenant>.<role>`, so global models have no roles.

## 10. Open decisions

1. **Product.** Is `Product` a device type (what a device is an instance of) or
   a catalog item the tenant sells? The fields above assume the first.
2. **Licence.** Atom is Apache-2.0; Proton likely the same.
3. **Solver distribution.** Require Z3 and cvc5 on the path, or bundle them in
   release builds?
4. **Money.** Integer minor units with a currency per field, or `decimal`?

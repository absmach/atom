# Neutron — design

Neutron is a **formal verifier and compiler** for application data models and
access rules, the kernel described in the
[Atom Framework Brief](https://claude.ai/artifact/JMcC5mBCQVp3JjaZBBT4W9).
It is standalone for now and is meant to become Atom's kernel crates.

Agents write the schema and the rules. Neutron **proves** what they wrote:
every property is checked for every caller, every record and every action, by
translating the rules into logic and handing them to an SMT solver. A property
either holds, or Neutron returns a concrete counterexample. Tests only cover the
cases someone thought of; Neutron covers the ones nobody did.

From a directory of TOML files Neutron produces:

- one typed **Schema IR**, the single model of the app;
- **proofs**: built-in safety properties plus properties the project declares,
  each with a proof result or a counterexample;
- a **semantic diff** between two versions of the rules: exactly which access
  was gained or lost, and under what condition;
- **SQL** for Postgres and SQLite (tables, constraints, migrations) and the
  access filters, lowered from the same logic that was proved;
- an in-memory **evaluator** with explanations, tested to agree with the SQL
  and with the solver encoding;
- **Studio**, a web and desktop app to see the data model, inspect what was
  generated, read proofs and counterexamples, and run everything against SQLite
  or Postgres.

Out of scope: the Atom runtime (gateway, sessions, WASM functions, events,
files). Neutron is what that runtime will embed.

---

## 1. What Neutron guarantees

Formal claims are only useful when their limits are stated. Every report
Neutron prints carries this contract.

| Result | Meaning |
|---|---|
| **Proved** | The property holds for every caller, record, field value, role assignment and time, under the stated semantics (section 4) and assumptions |
| **Refuted** | The property fails, and Neutron shows a concrete caller, record(s) and action that break it. The counterexample is replayed through the evaluator before it is reported |
| **Unknown** | The solver timed out or returned unknown. Never reported as passing; CI treats it as failure unless the property is marked `allow_unknown` |

**Trusted base.** A proof is a proof of the Policy IR under the SMT encoding.
Neutron reduces the distance from that to real behaviour in four ways:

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

Plain TOML, no custom syntax. Conditions are CEL strings restricted to a
fragment that is decidable and always lowerable to SQL.

### 2.1 Schema

```toml
# schema/app.toml
tenant = "Workspace"                  # model that is the tenant boundary

roles = ["admin", "editor", "viewer", "finance"]
[role_includes]                       # role inheritance, checked for cycles
admin  = ["editor"]
editor = ["viewer"]

[extend.User.fields]                  # add fields to a built-in model
title   = "text?"
manager = "User?"

[model.Project]
indexes = [["workspace", "status"]]

[model.Project.fields]
name    = { type = "text", length = [1, 120] }
owner   = "User"                                      # to-one
members = { type = "User[]", through = "Membership" } # many-to-many
status  = { enum = ["draft", "active", "archived"], default = "draft" }
budget  = "money?"
meta    = "json"

[model.Project.access]                # missing action = denied
read   = "caller in members || has_role('viewer')"
create = "has_role('editor')"
update = "caller == owner || has_role('editor')"
delete = "has_role('admin') && status != 'active'"
deny.delete         = "status == 'archived'"         # deny always wins
fields.budget.read  = "has_role('finance')"
fields.owner.update = "caller == owner"
```

### 2.2 Built-in models (prelude)

Written in the same TOML and shipped inside Neutron. A built-in is part of a
schema only when the schema uses it: the tenant names it, a field references
it, an `[extend.X]` block extends it, or it is listed in `use = [...]`.

| Model | Role | Core fields |
|---|---|---|
| `User` | Principal of kind `user` | `email` (unique), `name`, `status` |
| `Device` | Principal of kind `device` | `name`, `serial` (unique per tenant), `status`, `product: Product?` |
| `Product` | What a device is an instance of, or what the tenant offers | `name`, `sku` (unique per tenant) |
| `Membership` | A principal's place in a tenant, and the source of roles | `principal: User \| Device`, `tenant`, `roles: role[]`, `status` |

Users and devices share one principal identity, as in Atom's entity model, so a
rule's `caller` can be either, and `caller.kind` tells them apart.
`Membership` is included automatically whenever the schema declares both a
tenant and roles, because `has_role` is defined by it (section 4).

### 2.3 Properties to prove

```toml
# schema/access.props.toml
[[never]]
name   = "viewers never delete projects"
as     = "viewer"                     # role, or a CEL condition on caller
action = "delete Project"

[[always]]
name   = "only finance sees budgets"
action = "read Project.budget"
needs  = "has_role('finance')"        # allowed ⇒ condition holds

[[equivalent]]                        # two formulations must agree
name   = "update means owner or editor"
action = "update Project"
rule   = "caller == owner || has_role('editor') || has_role('admin')"
```

### 2.4 Concrete cases

Still supported for readable examples, and every counterexample can be saved
as one.

```toml
# schema/access.tests.toml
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
| V2 | `prove`: check every property in `access.props.toml` and every built-in property; result per property is proved, refuted or unknown, with solver, time and assumptions | P0 |
| V3 | Counterexamples are decoded into a caller, records, field values and an action in the project's own terms, replayed through the evaluator, and can be saved to `access.tests.toml` with one command | P0 |
| V4 | Built-in properties, proved for every schema with no setup: **tenant isolation**, **no self-granted access**, **writes imply reads**, **field rules hold** for every action that returns or changes the field, **no dead rules**, **no shadowed rules** (section 4.4) | P0 (first four), P1 (last two) |
| V5 | **Semantic diff** between two rule sets: for each action and field, is `new ∧ ¬old` satisfiable (access gained) or `old ∧ ¬new` (lost)? Each gain is reported with its condition and an example. Exit code fails when access widens without approval | P0 |
| V6 | Approvals: a committed `access.approved.toml` lists accepted widenings by property-level description; the diff passes when every gain is covered | P1 |
| V7 | Timeouts are configurable per property; unknown is never success | P0 |
| V8 | Run the same query on Z3 and cvc5 and fail on disagreement (`--cross-check`) | P1 |
| V9 | Differential testing harness: evaluator, SQL (SQLite and Postgres) and solver agree on generated instances; runs in CI on every change to Neutron | P0 |
| V10 | Schema-level verification by exact graph algorithms: every tenant-scoped model reaches the tenant by exactly one path; no reference crosses tenants (enforced in SQL with composite foreign keys on `(tenant_id, id)`); role inheritance has no cycles; relation inverses are consistent | P0 |
| V11 | Migration safety: prove that a migration cannot lose data or widen access (dropping a column, narrowing a type, relaxing a constraint) or require an explicit flag | P1 |
| V12 | Proof certificates from cvc5 checked by an independent checker; Lean model of the Policy IR semantics | P2 |

### 3.2 Schema compiler

| ID | Requirement | P |
|---|---|---|
| S1 | Read every `*.toml` under `schema/` as one schema; file order does not matter | P0 |
| S2 | Field shorthand (`"text"`, `"text?"`, `"User"`, `"User[]"`) and table form (`type`, `optional`, `default`, `length`, `range`, `enum`, `unique`, `through`, `on_delete`) | P0 |
| S3 | Scalar types: `text`, `int`, `bigint`, `bool`, `money` (integer minor units), `decimal(p,s)`, `uuid`, `timestamp`, `date`, `duration`, `json`, `enum` | P0 |
| S4 | Relations: to-one becomes a foreign key; `X[]` with `through` uses that join model; `X[]` without `through` gets a generated join table; inverses are inferred and named | P0 |
| S5 | Prelude (User, Device, Product, Membership) included on use; `[extend.X]` merges fields; a project model may replace a built-in if it satisfies the built-in's contract | P0 |
| S6 | Tenant propagation: every model with a path to the tenant gets a required tenant column; models without one are global, and the compiler lists them | P0 |
| S7 | Names: snake_case by default; `table`, `column`, `indexes`, `unique` overridable | P0 |
| S8 | Diagnostics: file, line, column, stable error code, all errors in one run, "did you mean" hints, `--json` for agents | P0 |
| S9 | Deterministic output: same input, byte-identical IR, SQL, SMT and reports | P0 |
| S10 | Schema IR serialisable to JSON and versioned; the only input to every generator | P0 |
| S11 | 200 models compile in under 100 ms; built-in proofs for 200 models in under 10 s | P1 |
| S12 | Introspect an existing database into schema TOML | P2 |

### 3.3 Policy language and engine

| ID | Requirement | P |
|---|---|---|
| P1 | Parse CEL and type-check each rule against its model: `caller` (id, kind, attributes of the caller's User or Device), the model's fields, to-one paths (`project.workspace.owner`), `now`, `has_role(name)`, literals | P0 |
| P2 | Accept only the fragment of section 5: comparisons, `&& \|\| !`, `in` on a relation or literal list, to-one paths, `has(field)`, `has_role`, `now` with integer and duration arithmetic. Anything else is a compile error naming the construct | P0 |
| P3 | Lower each rule to the Policy IR (section 6.3) | P0 |
| P4 | Semantics of section 4: missing rule denies, deny wins, tenant guard always added, unknown names are errors | P0 |
| P5 | Partial evaluation with the caller's roles known: `has_role` folds and the predicate simplifies before SQL is written | P0 |
| P6 | Lower to SQL predicates per dialect: membership becomes `EXISTS`, paths become joins or subqueries, `now` becomes a bound parameter | P0 |
| P7 | Evaluator with explain traces: rule, sub-expression values, decision | P0 |
| P8 | Field rules: read rules decide projection (null with a reason); update rules reject patches touching the field | P0 |
| P9 | Create rules see the new record; update rules see the stored row and `new.` for proposed values | P1 |
| P10 | Statements per action and role: `SELECT` for list and get, `UPDATE ... WHERE <rule> RETURNING`, `DELETE ... WHERE <rule>`, guarded `INSERT` | P0 |
| P11 | Agents as callers: `acts_for` a principal, capped by a role; allowed only if both the principal and the cap role are allowed | P1 |
| P12 | Presets (`owner_only`, `tenant_members`, `public_read`) that expand into ordinary rules, then are proved like any other | P1 |
| P13 | Quantifiers over to-many relations (`members.exists(m, ...)`, `all(...)`) | P2 |
| P14 | Temporal conditions: validity windows (`valid_from`, `valid_until`), recurring windows (weekdays, hours, time zone), durations relative to record timestamps (`now < created_at + duration('24h')`) | P2 |
| P15 | Policy functions: named, typed predicates outside CEL, treated as uninterpreted in proofs and listed as assumptions | P2 |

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
| U2 | **Source**: TOML editor with live diagnostics and CEL highlighting inside strings | P0 |
| U3 | **Proofs**: every property with proved, refuted or unknown, solver and time; a refuted property shows its counterexample **on the diagram** (caller, records and the path that grants access highlighted); "save as test case" | P0 |
| U4 | **Semantic diff**: gains and losses per role, action and field against a chosen base (git ref or snapshot), with conditions and examples | P0 |
| U5 | **Generated**: Schema IR, DDL per dialect, migration preview, Policy IR, folded SQL per action and role, SMT-LIB per property | P0 |
| U6 | **Matrix** and **explain playground** (principal, roles, agent cap, action, record; decision as a tree of sub-expression values) | P0 |
| U7 | **Sandbox** panel: SQLite or Postgres, apply, seed, run as, parity status | P0 / P1 |
| U8 | Live update when files change on disk, whether a person or an agent edited them | P0 |
| U9 | One codebase in the browser (`neutron studio`) and as a desktop app | P0 / P1 |
| U10 | Browser-only playground: compiler, solver and both databases running client-side | P2 |

### 3.8 Interfaces for agents and tools

| ID | Requirement | P |
|---|---|---|
| A1 | CLI: `neutron check \| build \| sql \| migrate \| access {prove, diff, explain, check, matrix, suggest} \| sandbox \| studio`, all with `--json` | P0 |
| A2 | One typed command API shared by CLI, HTTP, desktop and WASM | P0 |
| A3 | MCP server with `schema.read`, `access.prove`, `access.diff`, `access.explain`, `access.suggest` | P1 |
| A4 | Exit codes for CI: refuted, unknown, unapproved widening and compile errors each fail distinctly | P0 |

---

## 4. Semantics

Everything Neutron proves is about this definition. The evaluator, the SQL
lowering and the SMT encoding each implement it.

### 4.1 Domain

- **Principals** `P`: each has a `kind` (`user`, `device`; later `service`,
  `agent`) and the fields of its User or Device record.
- **Records** of each model `M`: field values, to-one references, to-many
  relation sets, and, for tenant-scoped models, `tenant(r)`.
- **Memberships**: `roles(p, t)`, the set of roles principal `p` holds in
  tenant `t`, closed under `role_includes`.
- **Time**: `now`, an integer number of seconds; durations are integers.

### 4.2 Decisions

For principal `p`, action `a` on record `r` of model `M`:

```
has_role(ρ)       ≡ ρ ∈ roles(p, tenant(r))                  (closed under includes)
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
| Tenant isolation | `∀p, a, r. allowed(p, a, r) ⇒ roles(p, tenant(r)) ≠ ∅` for tenant-scoped `M`, and every relation followed by a rule stays inside `tenant(r)` (V10 makes the second structural) |
| No self-granted access | `∀p, r, f, v. allowed(p, update f, r) ⇒ ∀a. allowed(p, a, r[f ↦ v]) ⇒ allowed(p, a, r)`: writing a field never gives the writer an action they did not already have |
| Writes imply reads | `∀p, r. allowed(p, update, r) ∨ allowed(p, delete, r) ⇒ allowed(p, read, r)` |
| Field rules hold | for each field rule, every generated statement that returns or changes the field is guarded by it (checked on the statement IR), and relation loads apply the target model's rules |
| No dead rules | each allow and deny is satisfiable: `∃p, r. allow_M,a(p, r)` |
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

The rule `update = "caller == owner || has_role('editor')"` on `Project`:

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
 schema/*.toml   access.props.toml   access.tests.toml   access.approved.toml
        │
 ┌──────▼──────────────────────────────────────────────────────────────────────┐
 │ core (pure: no I/O; builds natively and to wasm)                            │
 │                                                                             │
 │ syntax ─► schema ─► Schema IR ─┬─► sql:    DDL, statements, migrations      │
 │ TOML+spans  resolve, prelude,  ├─► policy: CEL ─► Policy IR                 │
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
    CLI     HTTP + WebSocket    Desktop (Tauri)    WASM          MCP
            server, file watch,  same host code    (playground)
            serves Studio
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

| Crate | Role | Depends on |
|---|---|---|
| `neutron-syntax` | TOML to raw AST with spans | `toml`, `serde_spanned` |
| `neutron-diag` | Diagnostics: codes, spans, text and JSON rendering | `miette` |
| `neutron-schema` | Prelude, `extend` merge, resolution, relations, tenant propagation, graph checks (V10) → Schema IR | syntax, diag |
| `neutron-policy` | CEL parse and type-check, Policy IR, folding, evaluator with traces | schema, `cel` (parser only) |
| `neutron-sql` | `Dialect` trait (Postgres, SQLite): DDL, filters, statements, migration diff | schema, policy |
| `neutron-verify` | SMT-LIB encoding, `Solver` trait, properties, built-ins, semantic diff, counterexample decoding and replay | schema, policy |
| `neutron-check` | Concrete cases, matrix, suggest | policy, verify |
| `neutron-engine` | The Engine API over the crates above | core crates |
| `neutron-solver` | Native `Solver` implementations: Z3 and cvc5 as processes | verify, `easy-smt` |
| `neutron-sandbox` | sqlx connections, apply, seed, run as, parity | engine, `sqlx` |
| `neutron-host` | Files, watching, HTTP + WebSocket server, serves Studio | engine, solver, sandbox |
| `neutron-cli` | The `neutron` binary | engine, host |
| `neutron-wasm` | Browser build of the engine (P2) | engine |
| `apps/studio` | The UI (SvelteKit) | generated TS types |
| `apps/desktop` | Tauri 2 shell, calling `neutron-host` in process | host |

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
| TOML with positions | `toml` + `serde_spanned` | Spans on every value for precise errors |
| Diagnostics | `miette` | Codes, spans and help; terminal and JSON output |
| CEL | `cel` 0.16 (cel-rust), parser only | Reuse the AST; Neutron owns the type-checker, Policy IR and backends. The fragment is small enough for a hand-written parser if needed |
| SMT encoding | SMT-LIB 2 text generated in the core | Solver-independent, readable, testable as golden files, works in wasm |
| Running solvers | `easy-smt` to drive **Z3** and **cvc5** as processes; `z3` crate (0.25) as an optional in-process backend | Processes keep the core pure and allow two solvers; cvc5 also produces proofs (V12) |
| SQL text | Own `Dialect` printer | Lowering is specific; parameters and quoting under our control |
| Databases | `sqlx` (SQLite, Postgres); `postgresql_embedded` 0.22 for the embedded server | Same stack as Atom |
| Server | `axum`, `tokio`, `tower-http`, `notify` | HTTP, WebSocket, static Studio, file watching |
| CLI | `clap` | |
| Shared types | `specta` (+ `tauri-specta`) | One definition for Rust, Studio and Tauri |
| Tests | `insta`, `proptest` | Golden outputs, differential and mutation testing |

Z3 and cvc5 are external binaries for development and CI. Studio's desktop
build can bundle them; the browser playground can use Z3's WASM build.

### 7.2 Studio: Svelte for web and desktop

| Need | Choice |
|---|---|
| App framework | **SvelteKit** with Svelte 5, static adapter, so the same build is served by `neutron studio` and embedded in Tauri |
| Desktop | **Tauri 2**, calling `neutron-host` in process; Linux, macOS, Windows |
| Data model diagram | **Svelte Flow** (`@xyflow/svelte`) with **elkjs** for automatic layout; custom nodes for models, edges for relations, a group node for the tenant; overlays for counterexamples |
| Editors | **CodeMirror 6** (framework independent): TOML with diagnostics, CEL inside strings, read-only SQL and SMT-LIB viewers |
| Tables (matrix, diff, rows) | TanStack Table's Svelte adapter, or plain table components if the adapter lags Svelte 5 |
| Components and styling | `bits-ui` (shadcn-svelte) + Tailwind |
| State | Svelte 5 runes and stores; one `EngineClient` interface with `TauriClient`, `HttpClient` (fetch + WebSocket) and later `WasmClient` |
| Browser playground (P2) | `neutron-wasm`, Z3 WASM, **sqlite-wasm** and **PGlite** (Postgres in WASM) |

### 7.3 Repository layout

```
neutron/
  Cargo.toml               workspace
  crates/
    syntax/ diag/ schema/ policy/ sql/ verify/ check/ engine/
    solver/ sandbox/ host/ cli/ wasm/
  apps/
    studio/                SvelteKit
    desktop/               Tauri 2
  prelude/                 User, Device, Product, Membership in TOML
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
| M1 Schema | S1–S10, V10, D1–D2; `neutron check`, `build`, `sql` | Three examples compile; DDL applies on SQLite and Postgres; golden tests |
| M2 Policy | P1–P8, P10; evaluator; `access explain` | Explain traces match the brief's examples |
| M3 Prove | V1–V5, V7, V9 with the first four built-ins; `access prove`, `access diff` | The brief's self-granted `owner` counterexample is found, decoded and fixed; diff lists the brief's member-delete widening |
| M4 Check | C1–C3, V3 save-as-case, V4 remaining built-ins, mutation tests | Every mutated example is caught |
| M5 Studio v1 | Host server; U1–U6, U8 in the browser | Editing TOML on disk updates the diagram, proofs and diff live |
| M6 Sandbox | B1–B4, U7, then B5 | "Run as" a counterexample's caller returns exactly the rows the proof predicts |
| M7 Desktop and more | Tauri (U9), V6, V8, V11, D3, P9, P11, P12, A3 | Desktop builds on three platforms; cross-checked proofs in CI |
| M8 Later | P13, P14, P15, C4, V12, U10 | |

---

## 9. Prototype (first iteration)

The first build trades breadth for an end-to-end loop: TOML in, proofs and
counterexamples out, visible in Studio. Later milestones split and harden it.

**Layout.** Three crates instead of thirteen, split along the same seams later:

| Crate | Contains |
|---|---|
| `neutron-core` | diagnostics, schema loader and resolver, prelude, CEL parser and type-checker, Policy IR, evaluator, SQL generator, SMT encoder, properties, diff, matrix, cases. Pure: takes sources, returns results; a `Solver` trait abstracts the solver |
| `neutron-z3` | `Solver` implemented with the `z3` crate, Z3 built from source (`bundled`), so no system install is needed |
| `neutron-cli` | `neutron` binary: `check`, `sql`, `prove`, `diff`, `matrix`, `explain`, `test`, `studio` (axum server with server-sent events for live reload) |
| `apps/studio` | SvelteKit + Svelte Flow + elkjs, built to static files served by `neutron studio` |

**Encoding choices.** Every entity is an integer id; every field read along a
path becomes its own constant (`r.owner`, `r.owner.kind`), and congruence is
added explicitly (`r = s ⇒ r.f = s.f`, Ackermann's reduction). Text is coded as
integers with one code per literal, which is exact because rules may only test
text for equality. The result is quantifier-free linear integer arithmetic with
booleans, and every model value maps directly back to a field of a record,
which is what makes counterexamples readable.

**Semantics fixed for the prototype.**

- A comparison that reads an unset optional field, or goes through an unset
  reference, is `false`. SQL lowering adds `IS NOT NULL` guards so `NOT` behaves
  the same in the database, the evaluator and the solver.
- Membership in the tenant is the guard; roles imply membership; a member may
  hold no roles.
- `as = "viewer"` in properties and the matrix means *exactly* the roles implied
  by `viewer`, so an admin (who includes viewer) does not refute "viewers never
  delete".
- **No self-granted access** is checked as: a caller allowed to update field
  `f` of record `r` must not, by writing any value to `f`, gain an action on `r`
  under any subset of their current roles. This catches "editor sets owner to
  self, keeps update after losing editor" and "editor adds self to members".
- The built-in `Membership` is the tenant membership. Project join models need
  their own names (`through = "ProjectMember"`); a missing `through` model is
  generated.
- `caller` exposes `id` and `kind`; attributes of the caller's User or Device
  record come later.

- `record` (or `id`) in a rule is the record itself, so a device can be
  allowed to read its own row: `caller == record`.

**Deviations from §7, to revisit.** Studio is a plain Vite + Svelte 5 app,
not SvelteKit (SvelteKit 3 had just been released; a static single page needs
nothing from it). The editor is a text area, not CodeMirror. Styling is
hand-written CSS instead of Tailwind and shadcn-svelte. Role inheritance in
`neutron diff` uses the new version's `role_includes` for both sides.

**Not in the prototype:** migrations diff, Postgres sandbox, cvc5, `new.`,
presets, agents as callers, quantifiers, temporal windows, desktop shell.

## 10. Open decisions

1. **Product.** Is `Product` a device type (what a device is an instance of) or
   a catalog item the tenant sells? The fields above assume the first.
2. **Licence.** Atom is Apache-2.0; Neutron likely the same.
3. **Solver distribution.** Require Z3 and cvc5 on the path, or bundle them in
   release builds?
4. **Money.** Integer minor units with a currency per field, or `decimal`?

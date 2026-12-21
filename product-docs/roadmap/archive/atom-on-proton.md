# Atom on Proton: one kernel, apps written in Cedar

> Historical document. See the [current roadmap](../MASTER-PLAN.md) for priorities.


[December 18 milestone · Proton query optimization](#proton-query-optimization)

Proposal, December 2026; for where it stands, see
[Where it stands](#where-it-stands-2026-12-11). Proof of concept on the
`proton` branch, worked together with the Proton repository. Backward
compatibility with today's Atom is not a goal. Magistrala is rebuilt as an app on top (Magistrala v2), not kept
as it is.

Atom keeps what nearly every app needs: identities, credentials, sessions,
tokens, tenants, memberships and groups, plus PKI, enrollment, broker auth and
callouts as generic features that can be left out. Its own authorization engine
and its generic resource store go. Proton becomes the only place where an
app's data and access rules are defined. Atom runs exactly what Proton compiled
and checked.

## The idea

The SQL that Proton checks must be the SQL the running app executes. So Atom
stops deciding access to app data on its own and runs the plans Proton
generates instead: list queries, single-record decisions and writes, all with
the caller supplied by Atom. Proton's built-in models (`User`, `Device`, the
tenant, `Membership`) stop being tables Proton generates and become views of
Atom's identity tables. A rule like "staff of this business may confirm a
booking" is written once in Cedar, proved in Studio, tested against SQLite and
Postgres, and enforced by the same query in production.

Checked in the code, not assumed:

- Atom is about 117k lines of Rust. Its authorization engine (`src/authz`) is
  about 18.9k lines, called from 14 GraphQL resolver files and from tenants,
  identity, certificates, files, broker auth and gRPC.
- Proton's list SQL does not check tenant membership: the sandbox checks it
  before running the query (`proton-core/src/sql.rs:7`,
  `proton-cli/src/sandbox.rs:215`).
- On Booking, `proton prove` runs 114 checks: 104 proved, 10 refuted, and 3 of
  the refuted ones disagree on replay through the evaluator and through Cedar.
- proton-core does not depend on SQLite, so it links into Atom next to sqlx
  without a `libsqlite3-sys` conflict.

## Atom today

An identity and authorization service with one configurable authorization
engine (PDP) at its centre. App data lives in a generic `resources` table, with
fields as JSONB attributes validated against JSON Schema profiles. Every module
that decides access goes through the engine's grant expansion.

Legend: **stays** · *changes* · ~~replaced by Proton~~

| Layer | Parts |
|---|---|
| Surfaces | *GraphQL admin API* · *gRPC: AuthService, AuthzService.Check, CertificateService* · **REST: auth, sessions, JWKS, files** · **MCP server** · ~~Custom API endpoints~~ |
| Domain services | **Identity: entities, credentials, sessions, access tokens, OAuth, email flows** · *Tenants, memberships, invitations* · **Principal groups** · ~~Object groups and their hierarchy~~ · ~~Resources with JSON Schema profiles~~ · *Files* · *PKI, certificates, EST enrollment* · *Broker auth with a topic grammar* · *Callouts to external policy services* |
| Authorization engine (PDP) | ~~Actions and where they apply~~ · ~~Permission blocks~~ · ~~Roles, role assignments, direct policies~~ · ~~ABAC conditions~~ · ~~Grant expansion `subject_effective_grants()`~~ · ~~Assignment guardrails~~ · ~~Explain~~ · *Scoped-token ceilings* |
| Platform | **Transactional event outbox** · **Audit log** · **Signing keys and JWKS** · *Redis cache of grant lookups* · *Soft delete, restore, purge* · **Rate limits, health, metrics** · *YAML bootstrap* |
| Storage | **Postgres or SQLite through sqlx** · *Identity and tenancy tables* · ~~`resources` table: app fields in JSONB~~ |

## Atom after

A kernel of identity and tenancy, an access layer that is proton-core, and a
repository that runs Proton's plans. Apps are Proton projects in Git. PKI,
enrollment, broker auth, callouts and files are generic features of a tool like
Atom: compiled in by default, left out with a Cargo feature, and they decide
access through the same `decide` call as everything else.

Legend: **stays** · *changes* · `new` · (optional module)

| Layer | Parts |
|---|---|
| Apps: Proton projects in Git | `Booking` · `Magistrala v2` · `any other app` |
| Surfaces | *GraphQL: identity admin and a generic app data API* · *gRPC: AuthService, Check over Cedar* · **REST: auth, sessions, JWKS** · **MCP server** |
| Access layer: proton-core | `Compiled app model` · `decide: one record, one action` · `List, decision and write plans with typed binds` · `Proofs, tests and access diff gate each revision` · `Platform rules: atom.cedar` |
| App repository | `Runs plans, check and write in one transaction` · `Outbox and audit inside that transaction` · `App migrations with their own ledger` |
| Kernel services: always on | **Identity: entities, credentials, sessions, access tokens, OAuth, email flows** · *Tenants, memberships holding role names, invitations* · **Principal groups** · *Scoped tokens with `Model:action` scopes* |
| Generic modules: Cargo features | (PKI, certificates, EST enrollment) · (Broker auth: topic to model and action) · (Callouts, consulted after Cedar allows) · (Files, readable with their record) |
| Platform | **Event outbox** · **Audit log** · **Signing keys and JWKS** · **Cache, never of decisions** · *Soft delete, restore, purge* · **Rate limits, health, metrics** · *YAML bootstrap: tenants, entities, memberships* |
| Storage | **Postgres or SQLite through sqlx** · *Identity tables back Proton's built-in models* · `Generated app tables: typed columns, foreign keys, indexes` |

## Module by module

| Module | Today | After |
|---|---|---|
| Identity | Entities, credentials, sessions, access tokens, OAuth, email change and recovery | Unchanged as services. Who may administer an identity is decided by `atom.cedar`, not by the engine. |
| Tenants and memberships | Memberships; roles come from role assignments and permission blocks | Membership rows hold role names declared by the app's tenant model (`@includes` gives inheritance). The role, block and assignment tables go. |
| Principal groups | Recursive membership, used in grants | Kept. Exposed to rules as a built-in model; how deep membership is followed is decision R2. |
| Object groups | A scope in the engine, organized as a tree | Gone from the kernel. An app that needs them models them in Cedar. |
| Resources and profiles | Generic store: JSONB attributes, JSON Schema profiles (#112) | Gone. Each model gets a generated table with typed columns, keys and indexes. |
| Authorization engine | Actions, permission blocks, roles, direct policies, conditions, explain, grant expansion: about 18.9k lines | Gone. Cedar policies, proton-core's evaluator and plans, and Proton's explain. |
| Guardrails | About 1.2k lines of hand-written checks when roles and groups are assigned | Gone where Proton's proofs cover the same case (`no_self_grant`, `tenant_isolation`). Checked rule by rule, not assumed. |
| Scoped access tokens | A ceiling made of permission blocks | A set of `Model:action` scopes, applied inside the plans. A scope can only narrow access, so every proof still holds. |
| PKI, certificates, EST | Always compiled; issuance gated by the engine | Cargo feature `pki`, on by default. Issuance is a Cedar action on the built-in entity models. |
| Broker auth | Topic grammar to tenant and object; decided by the engine | Cargo feature. The grammar maps a topic to a tenant, a model and a record; publish and subscribe are actions the app declares, decided by `decide`. |
| Callouts | External ALLOW or DENY before configured operations | Cargo feature, otherwise unchanged. Consulted after Cedar allows, so a callout can only narrow. |
| Files | Resources of kind `file` | Cargo feature. A built-in file model attached to an app record; reading the file follows the record's read rule. |
| Custom API endpoints | Configured endpoints | Removed for now. Later replaced by app functions that call the repository. |
| Event outbox and audit | Written inside each mutation's transaction | Unchanged. The app repository writes them inside the same transaction as the data. |
| GraphQL | Admin API; 14 resolver files call the engine | Identity admin gated by `decide`. A generic JSON API for app data first; types generated from the model later. |
| gRPC AuthzService.Check | Decided by the engine | `decide` over Cedar, for any model, built-in or app. |
| Bootstrap | Tenants, entities, resources, groups, permission blocks, roles, assignments | Tenants, entities, credentials and memberships with role names. |

## How a change reaches production

1. **Edit.** An agent or a person changes the Cedar models, rules, properties
   or tests.
2. **Check.** Proton compiles, proves, runs the tests on SQLite and Postgres,
   and diffs access against the running revision.
3. **Review.** Refuted or inconclusive checks block. Access that widened waits
   for a person, in Studio.
4. **Revision.** A hash of the sources, the migrations and the verification
   report, kept together.
5. **Install.** Atom checks for drift, applies the app migrations, loads the
   model and restarts.

## How a request is served

1. **Request.** A GraphQL query, a gRPC Check, or a broker publish or
   subscribe.
2. **Caller.** From the session or token: entity, kind, tenant, token scopes.
3. **Access context.** Membership and role names read from the kernel tables.
   Never taken from the client.
4. **Plan.** proton-core returns the list, decision or write plan for the
   model and dialect.
5. **Execute.** The repository binds the slots with sqlx and runs the plan in
   one transaction, with the outbox and audit.
6. **Response.** Built from the authorized columns only; hidden fields come
   back null.

If the SQL needs a different cast, predicate or cursor rule, the fix goes into
Proton's generator, so Studio, the tests and Atom all pick up the same
behaviour. Atom never edits a plan.

## Contracts between Proton and Atom

These are the only things the two sides agree on. Each one is a type in
proton-core or a table in Atom, with a test that checks it.

| Contract | What it is |
|---|---|
| Built-in models on kernel tables | `User` and `Device` map to `entities`, the tenant model to `tenants`, `Membership` to `tenant_memberships` (with a `roles` column), groups to principal groups. Keys are UUIDs. Proton generates no tables for them, and app tables reference them with real foreign keys, so purging a tenant cascades into its app data. The sandbox gets a copy of these tables; a test in Atom compares that copy with Atom's catalog. |
| Access context | Caller id and kind, tenant, whether the caller is a member, role names, token scopes, and `now`. Atom builds it from the session or token and the kernel tables. It is the only input about the caller that a plan accepts. |
| Plans | `ListPlan`, `DecisionPlan` and `WritePlan`: SQL for the dialect, bind slots that each name their source and type (caller, tenant, member, role, scope, filter, cursor, limit), and typed result columns. Membership and scopes are inside the SQL, so running the plan on its own cannot leak data. |
| App revision | The sources' hash, the migrations and the verification report. Atom refuses to start on drift, on a failed migration, or on a refuted or inconclusive check. |
| Platform rules | `atom.cedar`, shipped with Atom, decides actions on built-in models: invite, change a membership's roles, revoke a credential, issue a token or a certificate, create a tenant. An app adds rules for its own models; how it may change Atom's rules is decision R6. |
| Module hooks | Broker auth maps a topic to a tenant, a model, a record and an action, then calls `decide`. A callout runs after Cedar allows. Certificate issuance and file reads are `decide` calls on built-in models. |

## Decisions to make before code

| Decision | Options | Recommendation |
|---|---|---|
| R1 Roles | Declared in the app's Cedar schema; or defined as data at runtime (a role model holding allowed actions, read by the rules) | Declared in the schema, for v1. Today's Atom lets a tenant admin build roles at runtime; that stops. Phase 2 shows whether Magistrala v2 needs it. |
| R2 Hierarchies | Bounded depth; or an ancestor table kept up to date and read as a plain relation | Bounded depth until phase 2 shows a real need. Recursive inheritance cannot be expressed in Proton's decidable fragment. |
| R3 Platform admin | Principal attribute set only by bootstrap; or a role in a platform tenant | Principal attribute. A field rule makes it unwritable, and `no_self_grant` proves it. |
| R4 IDs | UUIDs everywhere; or UUIDs for built-in models and integers for app rows | UUIDs everywhere (v7, for index locality). One id type in plans, cursors and the API, and no counts leaked through ids. |
| R5 Where proton-core lives | Git dependency first; then a crate in Atom's workspace | Git dependency until milestone 1 fixes the interface; then move it. Studio, the CLI and Z3 stay separate. |
| R6 Platform rules | Apps may only add rules; or apps may replace `atom.cedar` | Add only, plus `forbid` rules. Platform properties are proved together with the app's. |
| R7 New revisions | Restart after migrating; or swap the model live | Restart. A live swap has to answer for requests still running against the old schema. |
| R8 Atom's Wave 1 roadmap | Keep #112 profiles, per-collection policies and AppSpec permission blocks; or replace them | Replace them. The AppSpec becomes the Proton project. Otherwise two ways to store and protect app data get built. |

## Risks, and how we find out early

| Risk | Why it matters | How we find out, or what limits it |
|---|---|---|
| Custom roles at runtime | If Magistrala v2 or other apps need tenant-defined roles, rules have to read roles as data, and proofs about them get weaker. | Phase 2 models Magistrala v2 before any Atom code. R1 is settled with that evidence. |
| Hierarchies | Group and channel trees need a transitive closure, which Proton cannot prove over and plain SQL cannot follow. | Phase 2 again. Bounded depth or an ancestor table, decided on the real model. |
| Trust in the prover | Once checks gate a release, a wrong result blocks a correct change or lets a wrong one through. Booking already shows 3 replay disagreements. | Step 1: a disagreement makes the check inconclusive and blocks. Fix the encoding bugs it surfaces before phase 3. |
| Broker latency | Every connect, publish and subscribe needs a decision, and Atom deliberately does not cache decisions. | Measured in milestone 2 against today's engine on the same data. |
| Identity schema in two places | The sandbox's copy of the identity tables can drift from Atom's, and the proofs then describe a different database. | A contract test in Atom compares the two catalogs, using Proton's drift tooling. |
| Control-plane behaviour changes silently | `atom.cedar` may allow or deny what today's gates do not. | Shadow mode in phase 5: both engines run, disagreements are logged, and each one is fixed or accepted before switching over. |
| Writes are new work | proton-core generates no INSERT or UPDATE for SQLite today; write rules exist only as Postgres row-level security. | Phase 4 builds the write plan: read through the filter, field rules, the check after the write, all in one transaction. |
| A big deletion | Removing the engine and its tables touches every module and is hard to undo. | Only after milestone 1 and shadow mode, subsystem by subsystem, each with its own approval. |

## Plan

Each numbered step is one commit under 300 lines, tests excluded, unless it
says otherwise. Phases 1 and 2 run in the Proton repository and change nothing
in Atom. The bet only becomes hard to reverse in phase 5, so the first
milestone has to hold before then.

### Phase 0: decide (no code)

1. Settle R1–R8 above, at least provisionally: R1 and R2 are confirmed in
   phase 2.
2. Commit `examples/booking` in Proton, which every later phase uses as its
   fixture.

Done when the decisions are written down here, with the reason for each.

### Phase 1: Proton's contract (Proton repository)

1. Replay disagreement makes a check inconclusive; Studio shows it and the CLI
   exits non-zero.
2. `ListPlan`: typed bind slots, placeholders per dialect, typed result
   columns.
3. Membership and token scopes inside the SQL; remove the sandbox's check
   before running the query.
4. `DecisionPlan` for one record and one action, from the same row filter.
5. Built-in models on host tables: fixed table and column mapping, UUID keys,
   no generated tables, a sandbox copy of the identity tables. Likely two or
   three commits.

Done when the sandbox runs only plans, with nothing checked outside them; every
list and decision still matches the evaluator; Booking compiles on UUIDs.

### Phase 2: Magistrala v2 on paper (Proton repository, alongside phase 1)

1. Model domains, clients, channels, connections and groups in Cedar as a
   Proton project.
2. Prove it, write test cases, run the lists on SQLite and Postgres.
3. Write down where roles or hierarchies do not fit.

Done when R1 and R2 are settled with evidence; if runtime roles are required,
the plan is revised before phase 3.

### Phase 3: Atom runs an app (Atom, `proton` branch) — milestone 1

1. Add proton-core; with `ATOM_APP_DIR` set, compile the project, check drift,
   apply app migrations with their own ledger, refuse to start on failure.
2. Add `roles` to `tenant_memberships`; build the access context from the
   session or token.
3. `app::repo::list` and one generic list endpoint (GraphQL `appList`, JSON).
4. Parity test: Booking fixtures loaded with real entities, tenants and
   sessions.

Done when every caller gets the same rows, hidden fields and page boundaries
from Atom as from Proton's sandbox, a non-member included.

### Phase 4: decisions and writes (both repositories)

1. `WritePlan` for update, then create and delete: read through the filter,
   field rules, the check after the write.
2. `decide` in the repository and behind gRPC `Check`.
3. Update and create through the repository, in one transaction with the
   outbox and audit.

Done when an allowed write changes the row, a denied one leaves it unchanged,
and both emit the right event.

### Phase 5: the control plane on Cedar (Atom)

1. Write `atom.cedar` for actions on built-in models, with properties of its
   own.
2. Shadow mode: the old engine and `decide` run side by side; disagreements
   are logged.
3. Switch identity, tenancy and the GraphQL gates to `decide`, one service per
   commit.

Done when shadow mode shows no disagreement that has not been fixed or accepted
as intended.

### Phase 6: generic modules (Atom; the Cargo features can start at any time)

1. Put PKI and EST, broker auth, callouts and files behind Cargo features, on
   by default; the build is tested with each one off.
2. Broker auth: topic to tenant, model, record and action, decided by
   `decide`.
3. Certificate issuance and file reads through `decide`; callouts after Cedar.

Done when every module decides through `decide`; none still calls the old
engine.

### Phase 7: delete (Atom)

1. Remove the engine, the guardrails, resources and profiles, object groups and
   their tables; slim the bootstrap. Far over 300 lines: asked for separately,
   split by subsystem.

Done when nothing references the old engine and the full test suite passes on
SQLite and Postgres.

### Phase 8: Magistrala v2 on Atom — milestone 2

1. Run the phase 2 project on Atom with broker auth.
2. Benchmark connect, publish and subscribe decisions against today's engine.

Done when broker latency is within budget and the hierarchy choice holds on
real data.

## Where it stands (2026-12-11)

Pushed on `proton` (last commit `368e41d`). Proton lives in this repository
under `proton/`. Atom decides only through Proton: its own engine, its
tables and everything kept only for it are gone. Both full integration suites
pass on PostgreSQL and SQLite, apart from the AMQP and PKI tests that need a
broker and a CA this machine does not run.

### Done, phase by phase

- **Phases 1 and 2 (Proton).** Plans with typed binds, membership and token
  scopes inside the SQL, decisions and writes, built-in models on Atom's
  tables. `proton prove` replays every solver example through the generated
  SQL; `proton fuzz` compares the evaluator with the SQL on random worlds.
  Magistrala is modelled as a Proton project (`examples/magistrala`).
- **Phases 3 and 4 (milestone 1).** Atom runs the app in `ATOM_APP_DIR` or its
  default one: `/app` lists, checks, explains, creates, updates and deletes
  records, manages grants and custom roles, all in one transaction with
  outbox and audit, on PostgreSQL and SQLite (`e857ad6`).
- **Phase 5 (the control plane on Cedar).** Atom's own objects are models of
  its default app (`crates/atom-app/project`), and every decision is a
  `proton::Check`:
  - `d7da96f` Proton decides alone; `ATOM_DECISIONS` and shadow mode go.
  - `f1a6408` The check API (`authzCheck`, `authzExplain`, `authzBulkCheck`,
    `authorizedObjectIds`, gRPC `Check`) asks the app's rules.
  - `828bbd0` Tenant roles live on the membership, by the names the app
    declares; `setTenantMemberRoles`; invitations carry role names.
  - `c0e1a90`, `0756749`, `a39b892` Tenants, entities, audit logs and API
    endpoints are listed as the app's rules allow.
  - Every check that names a tenant refuses an inactive or deleted tenant.
- **Phase 6 (generic modules), in part.** Broker topics address app models
  (`0beb049`); certificate issuance, file reads and custom endpoints decide
  through Proton.
- **Phase 7 (delete).** `cd54b3b` generic APIs, `d9f3875` object coordination,
  `4723838` the engine, `4dc9399` its data (roles, permission blocks,
  assignments, direct policies, actions, guardrails, the protected-object
  registry, resources, the grants and ceiling caches; migration 015),
  `d1009bb` object groups (016), `97d37ef` entity profiles (017), `368e41d`
  the view's profile columns.
- **Beyond the plan.** Scoped access tokens carry `Model:action` scopes
  (`f4abdfe`, migration 014), applied inside every plan. Docs, admin UI,
  contracts and the schema export follow the code.

### How it differed from the plan

- **No shadow-mode period.** Shadow mode existed (`ATOM_DECISIONS=shadow`)
  but was removed in the switch itself; the full suites on both databases
  were the safety net. Behaviour changes found on the way were fixed or
  accepted, for example: a permission held directly on one credential no
  longer counts; access to credentials follows the owning caller's
  `manage_credentials`.
- **Deletion came before milestone 2.** The engine is gone before the broker
  benchmark against it (phase 8.2) was run; that comparison can now only be
  made against a build of an older commit.
- **Roles (R1).** Roles are declared in the app's schema and held on
  memberships; at runtime, admins grant records from `@grant` templates and
  manage custom roles through `/app/roles`. Roles built from permission
  blocks are gone.
- **Callouts run before the rules, not after.** The GraphQL extension and the
  gRPC services consult callouts before any resolver runs. A callout can
  still only refuse, so it narrows either way; moving it after Cedar is open.
- **Commit size.** Two steps went over 300 lines: the token scopes backend
  (376 added) and the engine's data (about 1,100 added, mostly moved code and
  migrations, 21,000 removed).

### Breaking changes

- GraphQL: removed roles, permission blocks, policies, actions, resources,
  object groups, profiles, object coordination and leases, and the
  `entities` filters `profileId`, `parentGroupId`, `includeDescendants`;
  `Entity.objectGroupIds`, `profileId`, `profileVersionId` are gone.
- `createEntity` requires `kind`.
- Access tokens: `scopes` replace `permissions`, `replaceAccessTokenScopes`
  replaces `replaceAccessTokenPermissions`. Tokens scoped under the old
  ceiling hold no scope and allow nothing until re-minted.
- The check API takes `{subjectId, model, id, action, tenantId}`.
- gRPC alias resolution resolves entities only.
- Settings: `ATOM_DECISIONS`, `ATOM_BROKER_TOPIC_REF` and the
  `credential_ceiling` and `grants` cache TTLs are gone (188 settings).
- Events: 81 in the catalog; the engine's, resources', object groups' and
  profiles' events are gone.

### Open, for discussion

1. **Entity attributes.** Callers keep no attributes of their own: the
   `entities` view returns `{}`, yet the API and UI still accept
   `attributes`. Give them a home on the callers' tables, or drop the field.
2. **Principal groups** stay in the kernel (for rules, R2) but have no API.
3. **Custom API endpoints** are still there; the plan removes them until app
   functions replace them.
4. **Cargo features** for PKI and EST, broker auth, callouts and files
   (phase 6.1) are not done.
5. **The broker benchmark** (phase 8.2), now without the old engine to
   compare against.
6. **Callouts** before or after the rules (see above).
7. **Cross-tenant access (C5)** stays none.

### Not verified

- The docs site build has not been run since the docs pass.
- The quickstart has not been run end to end.
- `reference/product-requirements.mdx` is only partly rewritten and says so.

### Next (parked)

1. Decide the open points above.
2. Cargo features for the generic modules, each build tested with the module
   off.
3. Proton docs: `design.md` and CLI help for `context` in schemas and test
   cases, actions on built-in callers, `Agent`, diagnostics P0115 and P0119,
   `proton fuzz` and the SQL replay in `proton prove`.
4. A review pass over the `proton` branch, findings fixed.
5. Webhooks, then a change feed:

   Atom already has the outbox (events after commit, retried, to AMQP),
   callouts (allow or deny before an operation) and broker decisions.
   Missing: delivery for those without a broker.

   1. Webhooks as a second outbox sink: HTTP POST, HMAC-signed with a
      timestamp, backoff, a dead-letter state and replay of a delivery.
   2. Subscriptions are app records with their own Cedar rule for who may
      create them; every delivery is filtered by the subscriber's read rule
      at delivery time, so an event never reveals a record they cannot list
      and losing access stops delivery. Proton tests and proves it like any
      rule.
   3. Then a change feed over Server-Sent Events from the same filtered
      stream, resumable from an event id.

   Not WebSockets or GraphQL subscriptions: stateful connections break the
   stateless runtime, and per-connection decisions multiply; products needing
   realtime run their own broker, which Atom already authorizes.

## Not now

- Types generated per model for GraphQL and the SDK; a generic JSON API comes
  first.
- App functions (WASM or Deno): what they are written in does not change the
  plan.
- Postgres row-level security inside Atom, as a second line of defence behind
  the repository.
- `@materialize` access tables in Atom.
- Swapping a revision live, without a restart.
- A second solver.
- Merging the two repositories: proton-core moves only after milestone 1.

## Prior art

| Tool | Overlap |
|---|---|
| Supabase | Closest to the whole: auth, Postgres row-level security and a generated API. Rules are SQL policies, without proofs or a model above them. |
| ZenStack | Access rules written next to relational models and compiled into query filters. |
| Oso | A policy language with list filtering compiled to SQL. |
| cedar-sql | Experimental: Cedar policies to SQL, for single decisions and authorized lists. |
| Cedar SymCC | Symbolic comparison of Cedar policies, with counterexamples. |
| Cedar Designer, Gluu Policy Designer | Visual Cedar schema and policy editing with request testing. |

What none of them combine: one compiled model that is proved, whose generated
SQL is run against the evaluator on every test case, and which the runtime
executes unchanged.

## Proton query optimization

[Next milestone · tenant context for application operations](#tenant-context-for-application-operations)

Original estimate, December 18, 2026 · **about 2–3 weeks** for one engineer familiar
with Proton. One rule above all: **an optimization may change which rows the
database reads, never which rows the caller gets.** For every input — caller,
tenant, filters, sort, cursor, limit, total — the result is the same as
today's: the same ordered IDs, fields and masking, cursors and totals.

### What the benchmark showed

The Magistrala benchmark found discovery slow when a caller's
records sort late (a street at the end, one direct grant on the last device,
no access at all: 430–460 ms at 3M devices) and fast when they sort early
(7.6 ms). The plans, captured on a 10% copy (300k devices, PostgreSQL 18.7),
say why: every slow case is `Index Scan using device_pkey` with a filter,
removing rows until 50 match — about 299,000 of 300,000 for the last street,
all of them for a caller with no access.

The cause is the shape of the generated SQL, not a missing index or a cost
model. The read rule is one `OR` of access paths; some paths test bound flags
(`:role_operator = TRUE`), which no index can serve, so with
`ORDER BY id LIMIT 50` the only plan left is to walk the primary key.
`proton advise` reports nothing for Device: its indexes exist.

A hand-written rewrite of Device's list (below), run under the generic plans
Atom's prepared statements end up with, returned identical results in every
case:

| Case (300k devices) | Today | Rewrite |
|---|---:|---:|
| Last street, first page | 55 ms | 0.57 ms |
| One direct grant, last device | 55 ms | 0.17 ms |
| No access | 53 ms | 0.18 ms |
| Street 2, first page | 0.48 ms | 0.43 ms |
| Operator, first page | 0.14 ms | 0.28 ms |
| Street, exact total | 20 ms | 2.0 ms |
| Operator, exact total | 16 ms | 16 ms |

Two notes on the benchmark itself. Its "owner" is a direct grant: MG's Device
has no owner column, so ownership needs another fixture. And concurrent point
checks were served about one at a time (p50 ≈ clients ÷ throughput at 10, 50
and 100 clients); the pool (20) is not the cause. That is its own track below.

### The contract

The policy author defines which records and fields a caller may read; the
caller supplies filters, sort, cursor, limit and whether to count. An
optimization preserves, for every input:

- the ordered IDs of every page, and so every cursor;
- the fields returned and their masking;
- exact totals, never omitted or estimated;
- tenant isolation, soft deletion, token scopes, grant expiry;
- consistency: one statement, one snapshot, one `:now`, as today.

It never adds a filter the caller did not send, and nothing outside the
request (hints, configuration, statistics) can change a result.

### The rewrite

The read rule is `C ∧ F ∧ (A1 ∨ … ∨ An)`: the conjuncts every list carries
(tenant, soft delete, token scopes), the caller's filters, and the access
paths. Proton rewrites the list from the compiled rule, not from SQL text:

1. **Candidates per path**, each driven from the caller's side:

   | Path | Candidate source |
   |---|---|
   | Direct grant | The caller's grants on the model, joined to its IDs |
   | Group grant | The caller's group grants, their descendant groups, then the model's rows in them |
   | Workspace grant, tenant-wide role or platform flag | The tenant's rows in order (see 4) |
   | The caller itself | Its own ID |
   | Ownership column | The column's index |
   | Anything else | None: the whole list falls back to today's SQL |

2. **Union and re-check.** The candidate IDs are deduplicated, then the full
   original rule runs on those rows: `C ∧ F ∧ (A1 ∨ … ∨ An)`, unchanged.
   Nothing can appear that today's SQL would not return; projection, masking,
   sort and cursor are today's SQL over that set.
3. **Completeness** is what keeps anything from going missing: each source
   covers its path entirely, by construction from the path's shape. A path
   Proton cannot map makes the whole list fall back — never a partial
   rewrite.
4. **Tenant-wide callers stay on today's SQL.** Whether a caller reaches the
   whole tenant is known only at run time (bound flags, workspace grants), so
   one statement chooses: `CASE WHEN <tenant-wide> THEN (today) ELSE
   (rewrite) END`. Postgres evaluates only the branch taken. Without it a
   tenant-wide total was 8× slower.

Rules the compiler enforces, because each one otherwise loses or reorders
rows:

- A branch may carry its own `LIMIT` only when every row it yields passes the
  full rule and the caller's filters; otherwise a filter applied after the
  limit shortens the page.
- A limited branch sorts by the final key with `id` as the tie-break, and
  takes the same keyset cursor.
- Totals never use per-branch limits.
- Every branch and the re-check share the statement's binds (`:now`,
  `:tenant`, the caller), so expiry and isolation are decided once.
- The SQL fixes where the query starts. The planner cannot estimate an
  `ARRAY(subquery)` or a CTE: with a limit inside each branch it still walked
  the primary key, and joining candidates back with `IN` turned into a merge
  join that walked it too. Grant-first joins, and candidates passed as an
  array that becomes an index condition, avoided both.

### How equivalence is shown

- **Differential fuzzing.** `proton fuzz` already compares the evaluator with
  the SQL on random worlds. Extend it with random list inputs — filters,
  sorts, cursors, limits, totals — and compare today's SQL with the rewrite
  on SQLite and PostgreSQL: identical rows, fields and totals, page by page.
  `proton prove` replays its solver examples through both.
- **Named cases:** overlapping paths (two streets and five direct grants: the
  union, once), nested groups, expired grants, `NULL` references, token
  scopes, field rules, empty access, other tenants, a grant revoked or a
  device moved between pages.
- **Atom's suites** on both databases with the rewrite as the default.
- **Generic plans.** Atom's prepared statements switch to generic plans after
  five runs; plans are checked with `plan_cache_mode = force_generic_plan`.
- **Release gate:** zero differences. Proton keeps emitting today's SQL; Atom
  keeps a switch back to it, and a test-only mode runs both and compares.

### Order of work

| # | Step | Days |
|---|---|---:|
| 0 | Write the contract down as checks: what must match, and the page-to-page consistency there is today | ½ |
| 1 | Harness: MG at 300k, 1M and 3M; release build; generic plans; `EXPLAIN (ANALYZE, BUFFERS)` and SQLite's query plan captured; a load tool in place of the Python client | 2–3 |
| 2 | The rewrite in proton-core: classify paths, build branches under the rules above, re-check, guard, fall back; both dialects | 4–6 |
| 3 | Equivalence: list inputs in `proton fuzz`, the named cases, Atom's suites on both databases | 3–4 |
| 4 | The rewrite becomes Atom's default; the switch stays; docs; the benchmark before and after | 1–2 |
| — | Separate: why concurrent requests are served one at a time (release build, a load tool, per-request CPU, locks) | 1–2 |

**Performance gate**, separate from correctness: under generic plans no
caller without tenant-wide access walks the primary key, and at 3M devices:

| Operation | Observed | Target |
|---|---:|---:|
| Point check | 5.57 | ≤6 |
| Direct-grant discovery | 459.53 | ≤10 |
| Street discovery, early or late | 7.58 / 462.07 | ≤15 |
| Direct-grant discovery with total | 609.14 | ≤15 |
| Late street with total | 613.37 | ≤30 |
| No access | 427.93 | ≤10 |
| Operator listing | 7.38 | ≤10, no slower than today |

Milliseconds, p50, measured on a debug build at 92520fb; set a release-build
baseline first. Added cost is bounded absolutely (≤0.5 ms) rather than in
percent: on sub-millisecond lists a percentage means nothing. Exact totals for
tenant-wide callers stay at the speed of a full count; that is the price of
keeping them exact.

### Later

- Studio shows today's SQL beside the rewrite, which paths applied, and why a
  list fell back.
- `proton advise` learns from plans as well as columns: indexes for sorts on
  limited branches, such as `(group_id, id)` for large groups.
- `@materialize` already exists in Proton; materialized access tables start
  from it if a workload ever needs them.

### Dropped

Optimization modes, workload hints, adaptive strategy selection and a
cost-based optimizer. The rewrite is deterministic and needs none of them, and
each would be one more way for something outside the request to change a
result.

### Tenant context for application operations

**Every ordinary operation in a multi-tenant application runs inside one
tenant.** The application selects the tenant when it opens a workspace.
Listing records, fetching an ID, creating an order, moving a device and
sharing a folder all operate in that workspace. The developer should be
able to write ordinary application code without remembering to add a
tenant filter to each query or a tenant field to each new record.

Illustrative client usage, independent of the eventual transport syntax:

```text
shop = app.inTenant(shopA)
shop.list("Order", filters = { status: "paid" })
shop.create("Order", values = { customer: alice, total: 4200 })
shop.check("Order", orderId, "read")
```

The handle carries the tenant selection on every request. Two tabs can
operate in different shops concurrently. Switching workspaces creates a
new context and leaves in-flight requests alone. A tenant selection never
grants permission.

#### Establish the operation boundary first

At `d469bab`, handlers in `crates/atom-api/src/app.rs` repeatedly choose
`req.tenant_id.or(auth.tenant_id)` or its query equivalent. The identity's
home tenant and the workspace selected for this operation have different
meanings. A global identity can work in multiple tenants.

1. **Resolve once at entry.** Use one resolver across application entry
   points. Accept an explicit workspace selection or an unambiguous bound
   context. Enforce credential restrictions, tenant lifecycle and admission
   under the existing policy. Refuse missing or conflicting scope on a
   tenant operation before executing business logic. Never pick the first
   membership or infer a workspace from the target record.
2. **Pass the resolved context through the operation.** Services, Proton
   plans and storage use the same tenant for checks, explanations, reads,
   counts, joins, writes, memberships, grants and role changes. Each item
   of a bulk check resolves its own tenant under the same rules and never
   borrows another's. A record ID alone cannot switch it.
3. **Derive tenant ownership on create.** Fill the schema's tenant
   reference from context. Reject conflicting input, cross-tenant links
   and moves between tenants. Enforce scoped relationships and uniqueness
   in the database where the schema supports them. Recheck permissions
   for the action and fields within the selected tenant.
4. **Carry the boundary beyond SQL.** Use the same tenant in audit records,
   outbox events, tenant-dependent cache keys and queued work. Workers
   restore an explicit tenant context and apply the worker's authorization
   rules. No request inherits another request's workspace via process or
   connection state.
5. **Keep exceptions explicit.** Signing in, discovering available
   workspaces and platform administration can have their own scope.
   Shared identity records may be referenced from a tenant operation
   without widening its business data. Any cross-tenant administrative
   operation needs a separate authorization contract. Omitting a tenant
   from an ordinary request cannot invoke it.

**Single-tenant applications.** Atom runs every app inside tenants: an app
marks one model `@tenant` (P0176 otherwise), and a single-tenant app works
in its one record. A caller bound to that tenant can omit it. The server
still enforces the boundary, so adding another workspace leaves existing
operations scoped as before.

**Acceptance test.** Use one identity with different roles in shops A and
B. Run both contexts concurrently and reuse connections. Create without
supplying a shop field, list, count, check, update, join, share and revoke.
Verify that B's role never applies in A, a B-only ID cannot be used in A,
and the resulting events and background actions stay in the originating
shop. Repeat with missing and conflicting context, suspended membership
and a single bound workspace.

Start by tracing these operations and turning the acceptance test into
contract tests. Estimate the API and service changes from the gaps found.
Keep changes to missing-scope behavior separate from SQL equivalence tests.

#### Query optimization within the operation

Follow-up to `d469bab` · **5–8 engineering days for the query work only**. The
candidate rewrite, policy recheck, density probe, differential harness and
`ATOM_APP_LISTS=plain` rollback are already in place. This milestone covers
the remaining regressions and supersedes the original blanket prohibition
on primary-key scans.

Use the operation's tenant as the **logical prefix of a scoped query**. A shop listing
starts with that shop's items. Its candidate probe should not inspect the
whole catalog to decide whether to use the shop's index. PostgreSQL and
SQLite still choose physical access paths. Verify the work they actually do.

Use the compiled model scope and the effective request context. The number
of tenants currently stored never changes authorization. No new deployment
flag, workload hint or caller-supplied switch is required.

| Model and request | Required behavior |
|---|---|
| Scoped model, tenant T | Restrict target rows to T, using the declared reference column such as `shop_id` or `workspace_id`. Retain membership and policy checks. |
| Scoped model in a one-tenant installation | Keep exactly the same guard. Allow the planner to use a more selective ownership, grant or ordering index. Adding a second tenant must require no change to the policy or query. |
| Tenant root | Match the requested tenant by its primary key. |
| Optional tenant reference | Outside-tenant rows are reachable only in an explicitly supported outside-tenant operation. Missing workspace context on an ordinary tenant operation is an error. |
| Global model | Add no tenant predicate or synthetic tenant column. Retain soft deletion, permissions, token restrictions and user filters. |
| Scoped records referring to a global identity | Scope the records. Follow the existing relationship semantics for the identity. Do not invent a tenant constraint on the global table. |

One application can combine these cases. A broad tenant role, a filtered
request and a grant to one record must all preserve the existing ordered
pages, masked fields, joins, cursor behavior and exact totals. Each generated
statement retains its own snapshot and authorization time. A page and its
optional count remain separate statements.

#### Implementation order

| Step | Work | Days |
|---|---|---:|
| 1 | Fix the differential gate and preserve failing fixtures | 0.5 |
| 2 | Scope candidate sources and the density probe | 1–2 |
| 3 | Avoid unnecessary probes and evaluate index choices | 1–1.5 |
| 4 | Fix SQLite branch execution and compound-query limits | 1–1.5 |
| 5 | Run the matrix, compare plans and document rollout | 1.5–2.5 |

**1. Make differences fail the build.** In `proton-cli/src/main.rs`,
return failure for either decision or list mismatches. Report both counts,
rewritten requests and nonempty rewrites in text and JSON. Retain the seed
with each list difference. Test a list-only mismatch and fail a cursor walk
that exhausts its safety limit without finishing. Save the webshop, SQLite
branch and 501-alternative regressions as repeatable tests.

**2. Apply scope before estimating or collecting candidates.** Reuse
`sql::guard_on` and the existing grant traversal in `proton-core/src/sql.rs`.
Give the probe and the candidate query the same scoped sources. Apply the
target model's tenant and live-row guard to ownership, scalar, reference,
set and grant paths. For ID-only sources, use an existing proven scope
constraint or join back to the scoped target by key. Preserve the direction
of selective grant lookups. Only constrain a parent when the schema proves
that doing so preserves the original rule.

Keep the complete policy and caller filters on the final query. Push down
additional restrictions only when equivalent, including masking semantics.
Use the existing token reach for restricted IDs. Keep cursors out of counts.
If any allow alternative lacks a complete source, retain the plain query.

**3. Decide when candidate selection pays.** A boolean such as `listed`
can match most of a shop or a global catalog. Prefer plain ordered access
for broad flag-only rules and requests already bounded by a small ID set
unless measurements justify probing. Compare direct ownership, group and
grant lookups against the plain path. Test the current 10,000-row cutoff
on both sides. Its `UNION ALL` counts source hits, including duplicates.
Measure overlap before choosing a deduplication strategy. The threshold
may affect execution cost only.

| Workload | Index alternatives to measure |
|---|---|
| Ordered tenant list | Existing `(tenant_id, id)` or equivalent unique constraint |
| Scoped owner or street | `(tenant_id, owner_id, id)` or `(tenant_id, group_id, id)` versus an existing selective lookup |
| Global or one-tenant ownership | `(owner_id, id)` with the existing scope guard where applicable |
| Listed items | Ordered shop index versus a partial index on `(shop_id, id)` for listed rows |

Inspect existing indexes first. Measure write overhead and index size before
proposing a migration. Avoid redundant indexes and automatic DDL. A tenant
prefix in the logical query does not require every physical index to lead
with the tenant.

**4. Bound SQLite work.** In `proton-core/src/list.rs`, compare the current
outer branch guards with complementary `LIMIT CASE … ELSE 0 END` expressions.
Verify with SQLite VM step counts that the inactive branch does no large
scan. Test both directions and exact totals independently. Keep PostgreSQL's
branch structure where its plan skips the inactive side. Bound compound
terms in both the probe and ID union before emitting SQL. Fall back to plain
SQL when the dialect budget would be exceeded.

**5. Validate both deployment shapes.** Run each pair against the same
fixture, caller, timestamp and request. Use release builds for end-to-end
timings. Record database-only and HTTP measurements separately.

| Fixture | Required comparison |
|---|---|
| Webshop | Keep shop A at 100 listed items. Grow shop B from zero to 300k and 3M items, first unlisted and then listed. Repeat with one large shop and a global catalog. |
| Magistrala | 300k, 1M and 3M devices. Early, late and random IDs, direct grants, no access, overlapping groups, tenant-wide admin, explicit street filters and exact counts. |
| Clara and Atomic | Shared records, project membership, parent references and the same principal in multiple tenants. |
| Scope transitions | Start with one tenant, add another and repeat the first caller's requests. Include global identities, NULL tenant records, deleted rows, restricted tokens and missing membership. |
| Strategy boundaries | 9,999, 10,000 and 10,001 source hits, heavily duplicated hits, dense access, and 501 valid policy alternatives on SQLite. |

Capture PostgreSQL `EXPLAIN (ANALYZE, BUFFERS)` under automatic, forced
custom and forced generic plans. Check SQLite query plans and VM steps.
Use Atom's actual bound plans as well as compiler tests. Include joins,
sorted cursors, masked fields, principal groups and custom grant roles.

#### Release gates

- Zero unexplained differences in pages, values, masking, totals and errors.
  Require positive results for each supported path and explicit fallback
  tests. Repeat the focused Atom suites on both databases.
- On the indexed small-shop fixture, growing another shop must not introduce
  a full-catalog candidate scan or change the caller's results. Record rows
  examined and buffers or VM steps alongside p50 and p95.
- Preserve the earlier 3M sparse-discovery targets. For dense, global and
  single-tenant cases, compare against plain SQL under matched conditions.
  Use the earlier 0.5 ms added p50 budget for short queries. Investigate
  larger regressions before enabling a strategy for that shape.
- Keep `ATOM_APP_LISTS=plain` available throughout rollout. Publish the
  comparison and any unsupported shapes. Studio can later show the effective
  scope, candidate source, fallback reason and measured plans. Full Studio
  UI work, production index rollout and concurrency tuning are separate.

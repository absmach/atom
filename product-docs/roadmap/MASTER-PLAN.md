# Atom v2 roadmap

This is the active plan for Atom and Proton, updated 23 December 2026, and
the one place that says what is done and what is next. For shipping behavior
see the [product guide](../../docs/content/docs/index.mdx). The order below
describes dependencies and priority, without promising delivery dates.

An app author should be able to define records, relationships and access
rules together, then ship a working app without writing a second copy of
those rules. Simple apps should need only a Proton project and Atom.
More complex apps need a way to add business logic without taking over
authentication, authorization, transactions and event delivery.

The [Supabase comparison](research/atom-vs-supabase-v2.md) explains where
developers still need more flexibility and proposes ways to test the design.
Its experiments are separate from the agreed milestones.

## Status

| Milestone | What a developer can do when it ships | State |
| --- | --- | --- |
| [M72](#m72--conditional-writes-and-invariants) · Safe writes | Edit the revision they saw and trust the database to reject invalid records. | Done, 23 December 2026 |
| [M73](#m73--transactional-application-operations) · Transactions | Make several authorized changes together and safely retry after a lost response. | Several writes are made whole or not at all (`/app/write`). Named operations, retry keys and delivery are not started |
| [M74](#m74--complete-the-application-data-api) · Data API | Fetch one record, select related fields, compute summaries and write bounded batches. | One record by its id is read. The rest is not started |
| [M75](#m75--typed-apis-and-clients) · Clients | Build against the app's actual models and catch mistakes before sending a request. | Not started. OpenAPI exists for generated UIs |
| [M76](#m76--deployment-and-recovery) · Release | Preview a release on existing data, deploy it and rehearse recovery. | Partly: `proton deploy` refuses missing requirements and wider access that nobody accepted |
| [M77](#m77--delegated-agents) · Delegation | Give an agent limited authority for a task and trace who authorized each action. | Partly: agents have identities, and tokens can be scoped to an app's own actions |

Two plans beside the milestones are finished and archived: the
[shared core](archive/SHARED-CORE-PLAN.md) of Atom and Atom Studio, and the
[hardening](archive/HARDENING-PLAN.md) of both, which M72 was part of.
Since 24 December 2026 `proton prove` also shows that the generated SQL allows
what the rules allow, `proton fuzz` runs the writes, and `proton check --database`
compares a running database with the model.

### Next

1. The small leftovers below.
2. M73, led by one real case: publishing moves the active version and records the
   deployment in one transaction.
3. The rest of M74, then M75 on an API that has settled.
4. M76 and M77 when an app needs them.

Correctness and performance regressions block the affected milestone.
Existing deployment and credential defects take priority over new features.

### Small leftovers

- The script that takes the guide's pictures stops at `design-problem`: it waits for
  a Source button that does not come.
- `m28_amqp_mtls_local_principal` runs only by hand: it needs a FluxMQ broker with
  certificates.
- One app template end to end on v2, built through `proton agent run`.

### Waiting for a decision

- **Limits on sharing.** Whether someone who may share a record can be limited in
  which grants they give out. Proposed: an optional `grant_access` action that sees
  the template. Open: must an app declare it, at least where owners share their own
  records?
- **Callers who are not signed in.** Whether an app may have them at all.

### Left until something needs it

- A second guard in PostgreSQL: row-level security that keeps each request in its
  tenant, should the generated SQL ever not. Decided against on 24 December 2026.
  On a million records most requests took under 0.5 ms longer, but a search for a
  rare word went from 2 ms to over 800 ms, as it could not use its index. The SQL
  is proved to be the rule instead.
- Update rules that compare the old value with the new one. `@once` covers the case
  at hand.
- Cedar's validation time grows with models × rules: 3.1 s for 400 models. Return to
  it when a project has more than 200.
- Comparing access for a change in CI, against a git revision.
- [What a hosted product cannot use yet](#what-a-hosted-product-cannot-use-yet).

### How to keep this file

Status, leftovers and decisions are written here and nowhere else. A milestone large
enough for steps of its own gets one plan file in this directory, linked from its
row, with a log at the end. When it is done, copy what is left to the lists above
and move the file to `archive/`.

## What already exists

Atom uses Proton's schema and policies for app records and control-plane
decisions. Typed tables, tenant selection, field masking, record grants,
scoped tokens, authorized lists and single-record mutations are in place.
The same service operations back REST, GraphQL and MCP. Agent identities,
AMQP event delivery and Studio's project, SQL, test and proof tools already
exist. Keep tests for these while extending them. The old generic resource
store, permission blocks and AppSpec proposal are retired.

## M72 · Conditional writes and invariants

**Done.** `@revision` with `expected_revision`, conditions on a row (`@check`),
fields set once (`@once`) and times that do not overlap (`@no_overlap`), on both
databases. See [writes](../../docs/content/docs/guide/writes.mdx) and
[models](../../docs/content/docs/guide/models.mdx#revisions).

**Exit test.** Two editors submit changes to the same revision. Exactly one
commits. The other gets a conflict and creates no success event. Repeat with
an unauthorized caller, a deleted row and a revoked token. Verify constraints
on fresh and upgraded databases, including direct invalid inserts.

## M73 · Transactional application operations

`/app/write` makes up to 100 writes in one transaction, each checked by the
rules after those before it, with their events. What is below remains.

Start with named operations implemented in a small Rust example outside the
generic runtime. Prototype passing one transaction through existing Proton
plans before choosing how app authors distribute custom code.

- Bind the authenticated actor, tenant and token scopes once per attempt.
  Authorize the named action and its effects. Specify which facts must
  remain true at commit and protect them with constraints, locks or
  conditional writes. A direct CRUD call must not bypass those requirements.
- Commit changes, the retry result and required outbox entries together.
  Bind a retry key to actor, tenant, operation and input. Reject changed
  input and recheck access before replaying sensitive results.
  If delivery is required, refuse to run without a durable destination.
- Deliver external work after commit. Give consumers a stable event ID
  for deduplication. Document recovery if a downstream service fails.

**Exit tests.** Run the same execution interface against several apps.

| App example | Required outcome |
| --- | --- |
| Webshop | Two buyers race for the last item. One order wins, priced from stored data, with all lines and one payment request. |
| Clara | A reviewer can approve only the submitted revision. A concurrent edit invalidates approval. |
| Atomic | Publishing moves the active version and records deployment work together. A retry cannot queue a second deployment. |
| Booking | Two concurrent overlapping reservations cannot both succeed, even when they insert different rows. |
| Device fleet | A failed group assignment leaves no partially provisioned device. Atom retains ownership of credentials and identity lifecycle. |

Inject failures after each write and during outbox insertion. Test revocation
between attempts and recovery after losing the response to a successful commit.

## M74 · Complete the application data API

- `/app/get` reads one record by its id, as a filtered list would have it.
  Support field selection and bounded related projections.
- Add grouping and aggregates over authorized rows. Prevent a hidden field
  from leaking through filtering, grouping, sorting or counts.
- Define limits, error reporting and atomicity for bulk create, update and
  delete. Reuse M72 and M73. Keep the simplest single-record call cheap.

**Exit test.** Compare records, masks, ordering, cursors, totals and write
effects across REST, GraphQL and MCP. Include empty results, sparse access,
overlapping grants, denied batch members and conflicting revisions.

## M75 · Typed APIs and clients

Extend [Proton's existing OpenAPI generation](../../proton/crates/proton-engine/src/ui/contract.rs)
so it works independently of screen definitions. Generate model-specific
GraphQL types and a first typed SDK from the compiled app contract.
Start with TypeScript. Represent optional, hidden and
runtime-managed fields accurately. Generate tool inputs for agents from the
same contract. Reuse the shared operation services.

**Exit test.** A small client can discover, query, edit and handle a conflict
without hand-written wire types. Invalid fields fail during development.
CI detects drift after a schema or operation change.

## M76 · Deployment and recovery

Give the CLI and Studio the same release checks. Show schema, migration,
access and client contract diffs. Validate bootstrap requirements and
intentional omissions. Rehearse upgrades on populated databases, including
SQLite rebuilds. Provide one documented deployment command per supported
target and a recovery procedure covering database, files and key material.

**Exit test.** Start with a clean install, upgrade a populated app, interrupt
an upgrade and restore a consistent copy. Verify records, files, permissions
and pending work. Record recovery time and any data loss.

## M77 · Delegated agents

Build on [independent agent identities and MCP tests](../../crates/atom/tests/it/m60_app_grants.rs).
Add time-limited delegation, approvals bound to specific inputs and revisions,
and an activity history naming both the acting agent and the delegator.
Show the effective scope in Studio. Keep authoring credentials separate from
runtime credentials.

**Exit test.** Two agents act on the same data with different rights. Test
denied writes, restricted lists, changed inputs, expired approval, credential
rotation, revocation and cross-tenant attempts through MCP using each agent's
own credentials. Verify attribution and recheck authority at execution.

## Work that continues throughout

- **Correctness.** Run affected operations on PostgreSQL and SQLite through
  REST, GraphQL and MCP. Compare decisions with the evaluator where applicable.
  Include gRPC for existing integrations. Track unsupported cases and tests
  that did not run.
- **Performance.** Establish a reproducible baseline before changing hot paths.
  Keep small cases in CI and run 100k, 1M and 3M record fixtures separately.
  Include sparse and tenant-wide access, unrelated tenant growth, overlapping
  grants, joins, search, pagination, totals, denials and concurrent writes.
  Record query counts, plans, index size and maintenance cost, throughput and
  p50/p95 latency for SQL and end-to-end requests. Compare equivalent results
  on the same hardware and publish regressions.
- **Simplicity.** Keep a small app working from editable project files with
  no custom code. Check every proposed abstraction against several apps.
  Keep product rules in the app and measure any cost paid by ordinary CRUD.
  Defer a workflow language until repeated examples justify it.

### Query and scale checks

Keep a reproducible comparison with `ATOM_APP_LISTS=plain`. Compare the
same caller, clock, filters and database contents. Capture PostgreSQL
custom and generic plans with buffers, plus SQLite plans and VM steps.
Exercise late and early matches, zero matches, overlapping groups, token
restrictions, cursor walks and the SQLite compound-query limit.

Hold one shop at 100 listed items and grow an unrelated shop to 3M.
Require identical results and no extra full-catalog scan on the indexed
fixture. Repeat with sparse grants in a fleet, project memberships and
shared posts. Track exact totals separately. The [original performance
targets](archive/atom-on-proton.md#order-of-work) came from one workload
and a debug baseline. Re-establish release measurements before adopting
numerical budgets. Keep workload-specific indexes in app schemas.

## Candidates after the core milestones

These are decisions to revisit, in order. Promote a candidate only after
demonstrating a need in multiple apps and naming the simplest alternative.

1. **Delivery without a broker.** After M73, try a signed webhook destination
   with retry, replay and duplicate suppression. Check subscriber visibility
   at delivery. Then evaluate a resumable change feed against polling and
   authorized refetch. Test revocation, deletion and reconnect.
2. **Recurring work and authentication.** Try scheduled work through a
   scoped worker before introducing a scheduler. Evaluate MFA, recovery
   and passkeys with a browser client. Keep enterprise federation separate.
3. **Storage and search.** Measure resumable file transfer, full-text and
   vector retrieval under field and row restrictions. Compare optional
   adapters and database features against a portable implementation.
4. **Packaging and operations.** Evaluate optional builds for PKI, files,
   broker auth and callouts, deployment profiles and a verified transfer
   between databases. Measure the size and maintenance trade-off.

Commerce, CMS, industrial automation and cloud provisioning remain example
apps. Keep their models and processes outside the runtime. Revisit a hosted
function language, live schema swaps or materialized access only when a
concrete workload demonstrates the need.

## What a hosted product cannot use yet

A hosted product, multi-user and in the cloud, is to offer Studio's flow with pages
of its own. Found on 22 December 2026, and left until one needs it:

- **A model for questions.** `proton_harness::question::ask` takes none, and
  `fast` picks a small one for Claude Code alone. A turn takes one
  (`proton agent run --model`).
- **Going on when an agent stops.** Making the database and starting the app is
  in `proton-server/src/made.rs`, and looks at Studio's own terminals.
- **Several people on one new app.** Its state is one file in the project,
  without an author or a revision: the last to write wins.
- **The pages of the flow.** The steps of a new app, the look, and the canvas's
  search and Annotate bar are React in `proton/apps/studio`.
- **People.** `proton-server` knows one token and one project.

## Planning history

The [Atom on Proton plan](archive/atom-on-proton.md) preserves the original
integration decisions, benchmark methodology and tenant scenarios.
The [earlier universal backend plan](archive/universal-backend.md) preserves
the broader feature inventory and links to its research. Their schedules,
feature commitments and implementation assumptions are historical.

# Atom v2 roadmap

This is the active plan for Atom and Proton, updated 21 December 2026.
For shipping behavior see the [product guide](../../docs/content/docs/index.mdx).
M72–M77 are planned work. The order below describes dependencies and priority,
without promising delivery dates.

An app author should be able to define records, relationships and access
rules together, then ship a working app without writing a second copy of
those rules. Simple apps should need only a Proton project and Atom.
More complex apps need a way to add business logic without taking over
authentication, authorization, transactions and event delivery.

The [Supabase comparison](research/atom-vs-supabase-v2.md) explains where
developers still need more flexibility and proposes ways to test the design.
Its experiments are separate from the agreed milestones.

The [shared core plan](SHARED-CORE-PLAN.md) runs beside these milestones: one
policy engine, database explorer, access playground and set of UI parts for
Atom and Proton Studio.

## Priorities

| Priority | Milestone | What a developer can do when it ships |
| --- | --- | --- |
| P0 · First | [M72](#m72--conditional-writes-and-invariants) | Edit the revision they saw and trust the database to reject invalid records. |
| P0 · Next | [M73](#m73--transactional-application-operations) | Make several authorized changes together and safely retry after a lost response. |
| P1 · Data | [M74](#m74--complete-the-application-data-api) | Fetch one record, select related fields, compute summaries and write bounded batches. |
| P1 · Clients | [M75](#m75--typed-apis-and-clients) | Build against the app's actual models and catch mistakes before sending a request. |
| P1 · Release | [M76](#m76--deployment-and-recovery) | Preview a release on existing data, deploy it and rehearse recovery. |
| P2 · Delegation | [M77](#m77--delegated-agents) | Give an agent limited authority for a task and trace who authorized each action. |

**Start here.** Capture the ordinary update baseline. Write a failing
two-editor test on both backends. Decide how a schema opts into revision
checks, then implement the SQL guard and shared API contract. Demonstrate
one complete edit from a typed client before generalizing the SDK.

Correctness and performance regressions block the affected milestone.
Existing deployment and credential defects take priority over new features.
In particular, reconcile the Compose demo bootstrap with v2 before restoring
it as a first-run path. Exercise a clean deployment and sign-in in CI.

## What already exists

Atom uses Proton's schema and policies for app records and control-plane
decisions. Typed tables, tenant selection, field masking, record grants,
scoped tokens, authorized lists and single-record mutations are in place.
The same service operations back REST, GraphQL and MCP. Agent identities,
AMQP event delivery and Studio's project, SQL, test and proof tools already
exist. Keep tests for these while extending them. The old generic resource
store, permission blocks and AppSpec proposal are retired.

## M72 · Conditional writes and invariants

Atom already checks an update against the original and resulting record.
It can retry a concurrent write using a new snapshot. That still leaves a
client unable to say which revision it edited.

- Let the app opt a model into runtime-managed revisions. Specify which
  changes advance the revision, including membership edits. Keep client
  values and wall-clock timestamps out of revision generation.
- Carry the expected revision through update and delete into the authorized
  SQL statement. Preserve it on every retry. A conflict must reveal nothing
  about a record the caller cannot access.
- Start with row constraints that both databases can enforce, such as a
  positive quantity or a start time before an end time. Generate migrations
  and diagnose existing invalid rows before deployment. Cedar still decides
  who may change a valid record.

**Exit test.** Two editors submit changes to the same revision. Exactly one
commits. The other gets a conflict and creates no success event. Repeat with
an unauthorized caller, a deleted row and a revoked token. Verify constraints
on fresh and upgraded databases, including direct invalid inserts.

## M73 · Transactional application operations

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

- Add a direct read by ID using the same visibility and projection rules as
  a filtered list. Support field selection and bounded related projections.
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

## Work that starts with M72 and continues throughout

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

## Planning history

The [Atom on Proton plan](archive/atom-on-proton.md) preserves the original
integration decisions, benchmark methodology and tenant scenarios.
The [earlier universal backend plan](archive/universal-backend.md) preserves
the broader feature inventory and links to its research. Their schedules,
feature commitments and implementation assumptions are historical.

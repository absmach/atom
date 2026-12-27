# Atom v2 roadmap

This is the active plan for Atom and Proton, updated 27 December 2026, and the one place that says
what is done and what is next. For shipping behavior see the
[product guide](../../docs/content/docs/index.mdx). The order gives priority and dependencies,
without promising dates.

An app author should be able to define records, relationships and access rules together, then ship a
working app without writing a second copy of those rules. Simple apps should need only a Proton
project and Atom. More complex apps need a way to add business logic without taking over
authentication, authorization, transactions and event delivery.

## How the order is decided

1. Defects that lose, expose or block data.
2. Architecture that later work builds on and that is costly to change.
3. Speed, measured before and after.
4. Features on top of these.
5. Convenience.

**Atom stays independent of any example.** Work is judged by the workload shapes below. A feature
needs two unrelated schemas that use it. Example apps are a second check. They never set a limit, an
index or a target.

| Shape | What it tests |
| --- | --- |
| Owned | A caller sees a few of many records, through a field on them |
| Shared | Sparse direct and group grants that overlap |
| Nested | Containers many levels deep, with grants at any level |
| Broad | A role that sees the whole tenant, with exact totals |
| Uneven | A small tenant beside one 10,000 times its size |
| Contended | Many writers on one record, quantity or time interval |
| Decisions | Single checks at a high rate, denials included |

## Status

| Order | Milestone | True when it is done | State |
| --- | --- | --- | --- |
| 1 | [M78](#m78--a-fast-and-measured-runtime) · Runtime | Speed is known for every shape, and nothing outside Atom can stop a write | Not started |
| 2 | [M73](#m73--transactional-operations) · Operations | A business step is one authorized transaction that is safe to retry | Groups of writes are atomic (`/app/write`). The rest is not started |
| 3 | [M74](#m74--one-query-model) · Queries | A screen or a report takes one authorized request | One record by id. The rest is not started |
| 4 | [M75](#m75--typed-contract-and-clients) · Clients | A wrong field fails while developing | OpenAPI 3.1 per app (`proton openapi`) |
| 5 | [M76](#m76--upgrade-and-recovery) · Recovery | An upgrade and a restore are rehearsed on real amounts of data | `proton deploy` writes Compose files |
| 6 | [M77](#m77--delegated-agents) · Delegation | An agent acts for a person within limits, and history names both | Agent identities and scoped tokens |
| Beside 1 and 2 | [M79](#m79--release-gate) · Release gate | CI refuses a change that widens access or breaks a proof | Works only on a machine with an accepted state |

M72, safe writes, is done. So are the [shared core](archive/SHARED-CORE-PLAN.md) and the
[hardening](archive/HARDENING-PLAN.md).

M79 touches Proton's tools and not the runtime, so it can go on beside M78 and M73. M74 needs the
baseline of M78. M75 waits for M73 and M74 to settle. M77 builds on M73.

## M78 · A fast and measured runtime

1. **Delivery that holds nothing.** Claim events for a limited time, commit, publish, then mark them
   delivered. Continue until the queue is empty. An empty poll takes no write lock. Delivery stays at
   least once. Keep today's order, or document what changes.
2. **One request limit per operation**, the same over REST, GraphQL, MCP and gRPC. `/app/*` over REST
   has none today.
3. **A baseline.** A load tool in the repository with generated data for every shape: release build,
   both databases, 100k, 1M and 3M records, 1 to 100 clients. Cover filters, search, sorting, joins,
   totals, cursor walks and scoped tokens. Record p50 and p95, throughput, queries per request, time to
   compile a plan, database plans and index cost, with the hardware. CI checks query counts and plan
   shapes on small data, because times vary there.
4. **Concurrency.** Early measurements showed concurrent checks served one at a time. Find out whether
   that is still so, and why.
5. **Less work per request.** Set targets from the baseline, take the largest cost first, and stop when
   the targets hold. Candidates:
   - Answer a bulk check with one query per model and action.
   - Insert the events of a group together, and its audit rows together.
   - Save round trips between beginning a read and its result.
   - Size the statement cache for the number of different plans.
   - Let writers of one record wait in line, or pause between tries.
   - Page Atom's own lists by cursor, as app records are.

**Exit test.** With a broker that accepts and never answers, writes on both databases take as long as
without one. A backlog of 100,000 events drains without waiting between batches. Each change of step 5
shows the same rows, fields, order and totals as before, a gain in at least one shape, and no shape
more than 0.5 ms slower at p50.

## M73 · Transactional operations

`/app/write` makes up to 100 authorized writes in one transaction. What remains:

1. **Decide how an app's own code runs**, before building it. Write down the choice between Rust linked
   into a build of Atom, a sandboxed module and declared steps. Compare build effort, isolation,
   latency, time locks are held and debugging, on both databases. One rule is fixed: no transaction
   stays open across a network call. On SQLite it would stop every other writer.
2. **Retry keys**, first on the writes that exist. A key belongs to a caller, tenant, operation and
   input. The result is committed with the change. Changed input is refused, and access is checked
   again before a result is repeated. Keys expire. Certificate issuance has a ledger to learn from.
3. **Relative changes.** Add to or subtract from a number inside the write, held by the record's
   conditions, so that contended quantities need no read first.
4. **Named operations.** An operation is an action in the app's policy. Its code gets the caller, the
   tenant and authorized plans, never an open database connection. A direct write cannot skip a
   transition that an operation protects.
5. **Required delivery.** An operation that must hand work on refuses to run without a durable
   destination. Consumers recognize repeats by the event ID, which exists today.

**Exit test.** Each row passes in two schemas that share no models, on both databases.

| Property | Outcome |
| --- | --- |
| Last unit | Many callers race for a quantity of one. One succeeds, with everything that belongs to it |
| Bound approval | Approval names a revision. An edit made meanwhile invalidates it |
| Hand-off | A state change and the work it causes commit together. A retry adds nothing |
| Intervals | Two overlapping reservations cannot both succeed |
| Several records | A failure at any step leaves nothing behind |

Inject a failure after each write and during the event insert. Retry after a lost response, with
changed input and after access was revoked. Ordinary writes get no slower than the M78 baseline.

## M74 · One query model

1. **One description of a read** in Proton's compiler, which lists, counts, checks and what follows
   extend. Change the present builder only as far as this needs. If the baseline shows that compiling
   costs, reuse plans by this description. Its key holds which conditions on roles and request
   attributes are met, never the attributes' values, which have no limit. Values stay bound, and a
   decision is never cached.
2. **Field selection.** What is not asked for costs nothing, its access lookups included.
3. **Several sort fields**, with index advice.
4. **Related records** in both directions, with a limit per parent, in one statement.
5. **Grouping and aggregates** over records the caller may read. A hidden field cannot be learned by
   filtering, grouping, sorting or counting.
6. **Bulk changes** by set, with limits and errors per item, on top of M73.

**Exit test.** Compare rows, masks, order, cursors, totals and denials across REST, GraphQL and MCP,
for every shape on both databases, and against the evaluator. The number of statements does not grow
with the rows returned. The simplest list and single read stay within the M78 baseline.

## M75 · Typed contract and clients

- Derive one contract from the compiled app. Today it picks its models by the rules for screens and
  lives with the UI tools.
- Generate from it the OpenAPI file, GraphQL types per model, tool inputs for agents and a TypeScript
  client. Show optional, hidden and runtime-managed fields as they are.
- Measure what types per model cost at startup and in memory, with 200 models.

**Exit test.** A small client discovers, queries, edits and handles a conflict without hand-written
wire types. A wrong field fails while developing. CI finds a client that is out of date.

## M79 · Release gate

The parts exist. `proton prove` and `proton test` check a project, and `proton diff` compares two folders
but always reports success. `proton deploy` refuses missing requirements. It compares access only with a
state accepted on the same machine, and without one it says so and goes on. It runs no tests or proofs.

- One command that compares with a git revision: access, schema, indexes, migrations and the client
  contract.
- A strict mode fails without a baseline, on a failed or unknown proof, on failed or unexecuted tests
  and on wider access that nobody accepted. Skipped, unknown and not run are listed apart.
- One report, made in `proton-engine`, for the CLI, CI, Studio and MCP.
- Keep a counterexample as a test, and replay it against a running Atom.

**Exit test.** On a clean CI worker, a change that passes every test but widens access is stopped, with
an example of who gained what. Once accepted in the repository, it passes.

## M76 · Upgrade and recovery

- Rehearse upgrades on populated databases, SQLite rebuilds included. Report how long each migration
  blocks reads and writes.
- Document one way to deploy per supported target, and a restore of database, files and keys together.

**Exit test.** Install, fill, upgrade, interrupt an upgrade and restore. Records, files, permissions,
keys and waiting events agree. Record recovery time and any data loss at 1M records.

## M77 · Delegated agents

Build on [independent agent identities](../../crates/atom/tests/it/m60_app_grants.rs). A person lets an
agent do a bounded task. Approval binds tenant, operation, input, revision and expiry. History names the
agent and the person. Studio shows the effective scope. Credentials for writing an app stay apart from
those for running it.

**Exit test.** An agent approved for one revision cannot act on the next, after expiry, in another tenant
or after revocation. Rotating its credentials ends the old ones. Another agent cannot use the approval.
Run it through MCP with each agent's own credentials.

## Work that continues throughout

- **Correctness.** Run affected operations on both databases through REST, GraphQL and MCP, and gRPC
  where it applies. Compare with the evaluator. Name cases that are unsupported or did not run.
- **Performance.** A change to a hot path is compared with the M78 baseline on the same hardware.
  Results are compared first, then times. Keep `ATOM_APP_LISTS=plain` as the reference. Capture
  PostgreSQL's custom and generic plans with buffers, and SQLite's plans.
- **Simplicity.** A small app works from project files alone. Product rules stay in the app. Ordinary
  reads and writes do not pay for features they do not use.

## Small leftovers

- `checks.mdx` and `exercise.mdx` print 227 checks for the example. It has 256.
- The script that takes the guide's pictures stops at `design-problem`: it waits for a Source button
  that does not come.
- `m28_amqp_mtls_local_principal` runs only by hand: it needs a broker with certificates.
- One app template end to end on v2, built through `proton agent run`.

## Waiting for a decision

- **How an app's own code runs.** The first step of M73.
- **Limits on sharing.** Whether someone who may share a record can be limited in which grants they
  give out. Proposed: an optional `grant_access` action that sees the template. Open: must an app
  declare it, at least where owners share their own records?
- **Callers who are not signed in.** Whether an app may have them at all.

## Candidates

In order. Each needs two unrelated apps that want it, and the simplest alternative named.

1. **A first app without an agent.** A small SQLite project with two people who see different things,
   sample data and passing tests, changed and understood within five minutes.
2. **Delivery without a broker.** Signed webhooks with retry, replay and duplicate suppression. Check at
   delivery what the receiver may see.
3. **Live updates.** A notice that prompts an authorized read, compared with polling. Test revocation,
   deletion and reconnect.
4. **Sign-in.** MFA, passkeys and recovery. Enterprise federation is separate.
5. **Recurring work** through a scoped worker, before any scheduler of Atom's own.
6. **Files and search.** Resumable transfer, full text and vectors under field and row rules.
7. **Packaging.** Optional builds without PKI, files, broker auth or callouts. Deployment profiles. A
   verified move between databases. Linux on ARM64. Other systems stay paused.

## Left until something needs it

- A second guard in PostgreSQL by row-level security. Decided against on 24 December 2026: a search for
  a rare word went from 2 ms to over 800 ms. The SQL is proved to be the rule instead.
- Update rules that compare the old value with the new one. `@once` covers the case at hand.
- Cedar's validation time grows with models × rules: 3.1 s for 400 models. Return to it above 200.
- A workflow language, more database engines, live schema swaps and stored access.
- [What a hosted product cannot use yet](#what-a-hosted-product-cannot-use-yet).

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

## How to keep this file

Status, leftovers and decisions are written here and nowhere else. A milestone large enough for steps of
its own gets one plan file in this directory, linked from its row, with a log at the end. When it is
done, copy what is left to the lists above and move the file to `archive/`.

## Planning history

The [Atom on Proton plan](archive/atom-on-proton.md) and the
[earlier universal backend plan](archive/universal-backend.md) keep the original decisions, benchmark
methods and feature inventory. The [Supabase comparison](research/atom-vs-supabase-v2.md) says where
developers need more flexibility. Their schedules and targets are historical.

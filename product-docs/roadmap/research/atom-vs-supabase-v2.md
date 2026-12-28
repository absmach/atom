# Where Atom v2 can outperform Supabase

21 December 2026 · [Agreed roadmap](../MASTER-PLAN.md) · Atom `0548ff8` · Proton `2.0.0-rc.1`

**Choose Supabase today** for a web product that needs a TypeScript client,
custom database functions, scheduled jobs and live collaboration on day one.
A team that already knows SQL can solve unusual requirements directly in
Postgres. That flexibility matters as much as the feature list.

**Choose Atom today** when the hard part is deciding which records and
fields people, devices and agents may use, especially when the same app must
also run on SQLite. An app that needs several writes to succeed together
still needs additional implementation work.

**The opportunity** is to make a difficult change easy to review. Ask an
agent to add a reviewer role. Before deployment, show a specific reviewer
who gained access, which fields they can see, which operations they can
perform and what the database will do. Let the developer keep the example
as a regression test. This should work equally well for a hand-written change.

## Since then

28 December 2026, at Atom `d87c2bbc`. What the text below says of Atom predates this. The Supabase
side was not checked again.

- **The opportunity above exists.** `studio release` compares a project with what is out, and blocks
  wider access until a person approves it. It is in the CLI, in Studio and for agents. Keeping its example
  as a test is still done by hand.
- **Several writes together** have `/app/write`, retry keys and amounts to add. A shop can take the
  last item from stock once without code of its own.
- **Reports** have `/app/summary`: groups and sums over what the caller may read.
- **A first app** takes five minutes on SQLite, with no agent and no account.
- **Still behind**: code of one's own inside a transaction, a TypeScript client, nested lists of related
  records, scheduled jobs and live updates.

## A difference we could demonstrate

We added one permit to a temporary copy of the booking example. Marketplace
admins could now read a guest's contact email. The existing 60 policy cases
and 50 SQLite list comparisons still passed. They checked the cases in the
fixture, including an unrelated guest who still could not see the email.

`studio diff` found one changed decision among 108 checks. It produced an
example of a caller with the admin role who could already see the booking
and gained access to its email field. Both the evaluator and Cedar replayed
the before and after decisions as deny and allow. The verifier generated
the example caller from the policy model.

To reproduce from the repository root with the Proton CLI on PATH, run

```bash
work=$(mktemp -d)
cp -R examples/proton-app "$work/proposed"
cat >> "$work/proposed/schema/access.cedar" <<'CEDAR'

permit (principal, action == Action::"read.contactEmail", resource is Booking)
when { principal in resource.marketplace.admin };
CEDAR
studio test "$work/proposed" --sql
studio diff examples/proton-app "$work/proposed" --json
```

This is a useful starting point for a release review. The
[current comparison](../../../proton/crates/proton-core/src/verify.rs)
examines shared models, CRUD decisions and selected shared field actions.
It does not cover every custom action, new model, API response or external
effect. A successful CLI exit can still contain access changes. Show changed,
unknown, skipped and unexecuted cases separately. Replay examples through
Atom before describing them as runtime results.

Supabase already offers a [dashboard AI assistant that works with RLS](https://supabase.com/features/ai-assistant),
[MCP tools](https://supabase.com/docs/guides/ai-tools/mcp) and
[database tests including pgTAP](https://supabase.com/docs/guides/database/testing).
The useful distinction is that Proton found and explained a changed
permission for a case the author omitted. The same scenario makes a good
test for any competing tool.

## What a developer can build

| Task | Supabase today | Atom today | Recommendation |
| --- | --- | --- | --- |
| Model and query related data | [Declarative SQL schemas](https://supabase.com/docs/guides/local-development/declarative-database-schemas), [nested REST queries](https://supabase.com/docs/guides/database/joins-and-nesting), [GraphQL](https://supabase.com/docs/guides/graphql) and [generated TypeScript types](https://supabase.com/docs/guides/api/rest/generating-types). | Proton generates migrations for two databases. [List queries](../../../proton/crates/proton-core/src/list.rs) support filters, search, sorting, joins and cursors. [GraphQL app fields](../../../crates/atom-api/src/graphql/app.rs) carry JSON. | Close the client gap early. Generate types independently of Studio and test masked fields, nested results and conflicts in a working client. |
| Control which records and fields a caller sees | [Postgres RLS](https://supabase.com/docs/guides/database/postgres/row-level-security), [column privileges](https://supabase.com/docs/guides/database/postgres/column-level-security), views and functions give teams substantial control. Database policies can also protect access outside the API, depending on the database role. | [Proton and Atom](../../../docs/content/docs/architecture/proton.mdx) apply policy through generated SQL and shared operations. Direct SQL outside Atom does not automatically inherit those decisions. | Show the enforcement boundary explicitly. Keep custom operations on authorized plans. Separate checks on the existing row, valid transitions and constraints on stored data. |
| Reserve stock and create an order | A [database function](https://supabase.com/docs/guides/database/functions) called through PostgREST can own all writes in [one transaction](https://docs.postgrest.org/en/stable/references/transactions.html). [Postgres constraints](https://www.postgresql.org/docs/current/ddl-constraints.html) cover many invariants. | [Record writes](../../../crates/atom-app/src/writes/plans.rs) open their own transactions. The [API](../../../crates/atom-api/src/app.rs) commits each with its event when publishing is enabled. Multiple API calls can leave a partial order. | M72 and M73 are the most important gaps. Try checkout and a competing booking before finalizing the extension interface. |
| Add business logic and call other services | Use SQL functions for local transactions and [TypeScript Edge Functions](https://supabase.com/docs/guides/functions) for application code and external services. [Postgres extensions](https://supabase.com/docs/guides/database/extensions) expand the available tools. | [Custom endpoints](../../../crates/atom-api/src/api_endpoints/handlers.rs) execute GraphQL. Callouts can refuse work. Neither provides a general application function with a transaction. | Keep arbitrary network calls outside database transactions. Make a custom operation callable from any client without exposing raw SQL. |
| Schedule work and recover from failure | [Queues](https://supabase.com/docs/guides/queues), [Cron](https://supabase.com/docs/guides/cron) and [database webhooks](https://supabase.com/docs/guides/database/webhooks) cover common jobs. | The [event outbox](../../../crates/atom-platform/src/events/mod.rs) optionally publishes to AMQP with at-least-once delivery. It does not schedule app jobs or track their completion. | First show a worker consuming committed work, deduplicating it and recovering after downtime. Try an external scheduler with a scoped identity before adding one to Atom. |
| Update a live dashboard | [Realtime](https://supabase.com/docs/guides/realtime) provides database changes, broadcast and presence. | Broker authorization and events exist. The [GraphQL schema](../../../crates/atom-api/src/graphql/schema.rs) has no subscriptions. | Prototype a notification that prompts an authorized re-read. Test revocation and reconnect. Presence and chat need separate justification. |
| Sign in users and machines | [Auth](https://supabase.com/docs/guides/auth) includes social sign-in, magic links and OTP, with [MFA](https://supabase.com/docs/guides/auth/auth-mfa) available. | Atom combines [human sign-in](../../../crates/atom-domain/src/identity/), tenant membership, scoped credentials, [PKI](../../../crates/atom-pki/src/) and [agent access](../../../crates/atom/tests/it/m60_app_grants.rs). | Offer a short, tested browser sign-in example. Evaluate MFA and recovery ahead of adding many providers. Keep agent delegation distinct from developer access to a project. |
| Deliver files and add semantic search | [Storage](https://supabase.com/docs/guides/storage) includes resumable uploads and a CDN. [Vector columns](https://supabase.com/docs/guides/ai/vector-columns) use pgvector. | [Files](../../../crates/atom-files/src/) have app authorization, signed URLs and storage adapters. Proton supports text search. Vector ranking is a separate capability. | Integrate delivery infrastructure. For vector search, demonstrate exact authorized top-k results before offering an adapter. Filtering an unrestricted top-k afterward gives incomplete results. |
| Preview and recover a release | [Local development](https://supabase.com/docs/guides/local-development), [preview branches](https://supabase.com/docs/guides/deployment/branching) and [managed backups](https://supabase.com/docs/guides/platform/backups). Database backups exclude stored file contents. | [Studio and CLI](../../../proton/README.md) support seeds, migrations, proofs, access comparisons and role-based UI checks. Deployment and recovery still require operator work. | Make a disposable, populated rehearsal produce one report covering data, access, client changes and restore results. Verify file contents and access after recovery. |

## How to add flexibility without making every app harder

Keep one ordinary path. A developer can start with a schema, policy and
fixtures, run locally on SQLite and call the generated client. A developer
who prefers their own editor, UI framework or coding agent can use the CLI.
No AI subscription, worker, broker or extension language should be necessary
for a basic CRUD app.

### When a rule needs more than CRUD

Use a review workflow to decide where each responsibility belongs.

| Requirement | Owner | Failure to test |
| --- | --- | --- |
| An assigned reviewer may approve a submitted draft. | App policy, evaluated through Proton with Atom's caller and tenant. | Another reviewer, a revoked grant or a narrower token cannot approve. |
| A person must approve the exact revision they read. | Conditional database write under the M72 contract. | A concurrent edit leaves the new draft unapproved. |
| The approval and publication request must survive together. | A named M73 operation inside one transaction. | Failure to enqueue rolls everything back. Direct edits cannot set protected approval state. |
| A provider may time out after accepting publication. | An external worker using a stable operation ID and provider-specific reconciliation. | Redelivery cannot silently produce a second publication. |

The app supplies the transition. Atom owns the transaction and the caller.
Proton compiles the access rules. A custom operation needs a declared
permission for its effects, including writes unavailable to direct CRUD.
Giving a function an unrestricted database connection would defeat this
design. Requiring every internal effect to be directly writable by the
caller would also defeat it.

**The hard product decision is how to ship custom operations.** A Rust
prototype is enough to validate transaction ownership. Requiring every app
author to rebuild Atom would put it at a disadvantage against Supabase.
Before picking a plugin format, use the same interface for checkout and
revision approval. Record every change to Atom that the second app needs.
Keep external integrations in ordinary services using a typed client.
If developers routinely need custom code inside transactions, evaluate
a portable module against the
Rust prototype for build steps, isolation, debugging, latency and rollback.
Keep one operation contract across languages. Avoid designing a workflow
language and a plugin system at the same time.

### Three experiments alongside the roadmap

These are proposals. They do not change the M72–M77 sequence.

1. **Make the first useful app easier during M72.** Extract a headless
   contract generator from [the UI generator](../../../proton/crates/proton-engine/src/ui/contract.rs).
   In a temporary copy of the booking project, `studio ui plan` followed by
   `studio ui prepare` produced 11 API paths and 22 schemas. Today that
   process selects models through screens. Try a typed TypeScript client for
   reading a masked booking and handling a stale edit without creating a UI
   project first. Feed the result into M75.
2. **Show the impact of a change during M73.** Combine existing migration
   and access comparisons with examples replayed as real API callers.
   Include affected fields, new actions, query plans and unverified cases.
   Let the author accept an intentional access change as a test fixture.
   Compare a simple role edit with a new approval action. Carry this into M76.
3. **Try live updates after the worker example.** Notify an open client
   that its authorized view may have changed. Refetch using the normal query.
   Keep restricted IDs, values and activity out of unauthorized notifications.
   Measure reconnect behavior and database load. If a periodic refresh meets
   the same product need more cheaply, keep that simpler approach.

## How to decide whether Atom actually wins

Run equivalent tasks against both products using fresh projects, the same
fixtures and explicit expected outcomes. Allow each platform its natural
tools. Compare local PostgreSQL first. Report managed Supabase operations
and Atom's SQLite deployment separately. Count application code, repeated
policy conditions, manual steps, required services and time to the first
correct result. Include failed attempts. Measure p50/p95 latency, throughput
and query plans on matched hardware before drawing performance conclusions.

| Trial | Minimum result | Where Atom should do better |
| --- | --- | --- |
| Small service | A tenant member signs in, reads an assigned task and edits it. Another tenant sees nothing. | Fewer setup steps and no custom backend code. |
| Clara | Add a reviewer role, hide private notes and approve the submitted revision once. | Show the newly visible field and a reproducible caller example before release. |
| Webshop and booking | Race for the last unit and for overlapping time slots. Retry after losing the response. | One policy definition across operations and ordinary reads, with correct rollback on both databases. |
| Atomic | Deploy a changed schema and policy to an existing app, then restore its database and files. | One rehearsal identifies data changes, access changes and broken client assumptions. |
| Device fleet | Give an agent sparse access among millions of records, then revoke it during use. | Preserve identity and policy across the API and broker. Demonstrate the query cost with measured plans. |

### Evidence and limits

The comparison uses the linked official documentation and Atom source.
We ran Proton's fixture checks with `--sql` on SQLite and `--pg` on a
temporary PostgreSQL 18.7 instance. These are compiler and SQL tests.

| Fixture | Policy cases passed per backend | SQLite list comparisons passed |
| --- | ---: | ---: |
| [Booking](../../../examples/proton-app/) | 60 | 50 |
| [Magistrala](../../../examples/magistrala/) | 56 | 80 |
| Webshop, local sample | 6 | 18 |
| Clara, local sample | 5 | 10 |
| Atomic, local sample | 4 | 18 |
| **Total** | **131** | **176** |

The three local samples were untracked, simplified projects. The totals do
not represent production integrations. The access-change experiment used
SQLite and the verifier. A separate SQLite quick start checked readiness, login and model discovery.
We did not deploy Supabase or measure comparative speed, cost or setup time.

# Jobs and functions

**Started on 1 January 2027**, in the order of work below. Status is kept in the
[roadmap](MASTER-PLAN.md#jobs-and-functions), and what was decided on the way in the [log](#log).

Today an app's own code runs in Atom as an operation, in one transaction with no network access. An app that
needs mail, a payment, a webhook, a reminder or a daily run has to write a server, with a queue and a clock of
its own. The declarations of M87 to M89 below are proposals.

**The apps here are only examples.** Shops, lending and posts show a shape. None of them gives Atom a name, a
limit or a special case. What only one app needs stays in that app.

## Overview

**A job says when work starts.** Pick the simplest way to run it. Callers can also invoke operations and
functions directly.

| The work | Runs as | Needs beside Atom | Part |
| --- | --- | --- | --- |
| Reads and writes records: release a hold, mark a loan as overdue | An operation | Nothing, also on SQLite | [M87](#m87--jobs-that-run-operations) |
| Calls another service: mail, a payment, AI | A function, in TypeScript | Nothing | [M88](#m88--functions-that-call-other-services) |
| Takes more than a minute, or needs packages or other programs | Your own server | That server | [M89](#m89--jobs-for-your-own-server) |

Order of work:

1. Calls in tests, from [M79](MASTER-PLAN.md#m79--release-gate).
2. [Typed results and aggregates](#typed-results-and-aggregates).
3. M87: one-off jobs, then recurring ones.
4. M88: called functions and webhooks, which need typed results, then background functions, which need M87.
5. M89, which needs M87 and not M88.

## Atom and FluxMQ

**Use Atom's database for jobs and FluxMQ for distributing events.** A job has one current claim and may take
several attempts. A published event can have many independent readers. Supabase also keeps
[its queues](https://supabase.com/docs/guides/queues) in the database through PGMQ, which requires PostgreSQL.

| Atom keeps | FluxMQ has, and Atom does not build |
| --- | --- |
| The outbox: an event commits with its write | Many readers of one event, each at its own pace |
| Jobs and the clock | Streams that can be read again |
| The rules: who may publish and subscribe | Connections to browsers and devices, and live updates of screens |

On SQLite and PostgreSQL a job can commit with its cause, wait until due and recover with the app's database. A
broker would still need a transactional hand-off and a second recovery procedure. Keep the outbox, publisher and
`atom-broker` in Atom. Jobs work with events off.

Revisit broker delivery only if measured load justifies operating another store. FluxMQ was last read on
1 January 2027 at `3228fd5b3`, source and open pull requests only. Check again then: retention before the first
reader (#746), competing consumers sharing an AMQP connection (#780), claims longer than 30 seconds, attempts per
queue and delayed publication.

## Typed results and aggregates

**Done on 1 January 2027.** [How to use them](../../docs/content/docs/guide/code.mdx). What was decided is in the
[log](#log).

Keep the simple record result. Also let an operation return a scalar or a small, declared set of fields. For
example, a reservation can report how much stock remains, without a second request that races with the next buyer.

```toml
[operations."Item.reserve"]
input = { quantity = "Long" }
result = { reservation = "Reservation", total = "Long", remaining = "Long" }
handler = "operations/reserve.ts#reserve"
```

1. **One declaration** serves operations and M88 functions. Check it in Proton, validate the answer at runtime and
   generate REST, GraphQL, MCP and the TypeScript and Go clients from the same types. Reject a malformed
   operation result before commit. A record reference names a record the operation read or wrote. Returning its id
   does not give permission to read the record.
2. **A repeated call gets the same answer.** A retry key keeps only the ids of records today (`write_keys`). Keep the
   declared answer beside them, with matching migrations on both databases, and forget it with the key after a
   day. Do not run the writes again. An answer may hold values that the caller could no longer read, so check
   the caller's right again, and refuse when it cannot be established.
3. **Aggregates.** Give TypeScript and Rust operations `exists`, `count` and `summary` on their own connection and
   snapshot, including their earlier writes. Reuse M74's authorized plans, field restrictions and filters. Stop at
   the first match for `exists`. Keep aggregation in SQL. A count of visible rows cannot enforce a limit on
   records the caller cannot see.

**Exit tests.** Try one operation in each of two unrelated schemas, over all three APIs on both databases. Compare
aggregates with authorized lists, including empty results, hidden fields and overlapping grants. Verify rollback,
duplicate calls, a lost response, revoked access before a repeat and a pool of one. Measure statements and latency
against separate reads.

## M87 · Jobs that run operations

Three declarations, from three unrelated apps:

```toml
[jobs.release_hold]              # follows a write
after = "Reservation.create"
delay = "15m"
run = "Reservation.release"
role = "shop-jobs"

[jobs.publish_post]              # scheduled by an operation
run = "Post.publish"
role = "editorial-jobs"

[jobs.mark_overdue]              # once for each active tenant
every = "1d"
at = "02:00"
run = "Company.mark_overdue"
role = "lending-jobs"
```

For a business decision or a time chosen by the user, schedule the job inside an operation:

```ts
if (post.publishAt == null) {
  await jobs.enqueue("publish_post", post.id)
} else {
  await jobs.schedule("publish_post", post.id, post.publishAt)
}
```

### One-off jobs

1. **Declare the target.** A create trigger uses the created record. A named operation trigger uses its result record,
   which may be another model than the one it was called on. For a structured or scalar result, enqueue explicitly.
   Keep conditions in application code. There are no automatic update triggers. For scheduled operations Proton
   checks that the operation accepts the target and a service account and needs no input. An internal job cannot
   follow deletion of its target.
2. **Limit what can be enqueued.** A job may hold more rights than the person who caused it. So an operation can
   enqueue only for a record it read or wrote in the same call and tenant, the check that its result already has.
   Each explicit enqueue counts as one of its 100 writes.
3. **Commit the work.** Use one jobs table with matching migrations on both databases. Save the declaration name,
   tenant, target, initiating actor, due time, step and stable job id. Keep application data in the record. Add the
   job in the transaction of the write or operation before `audit::commit_all`. A rollback or a replay of a
   committed request creates no extra job.
4. **Claim.** Index pending work by due time. Claim a bounded batch in a short transaction, following
   [the outbox](../../crates/atom-platform/src/events/repository/mod.rs). Give each attempt a fresh claim id and
   expiry. Wake the local worker after commit and poll with a bounded wait to recover missed wakeups and work added
   by other processes. An app without jobs needs no poller.
5. **Authorize.** Use an Atom-managed service account with the declared platform role. Cedar must permit the action
   and each read and write in that tenant. Record both initiator and executor in history. Read current state,
   including the due date: a paid hold or a withdrawn post should do nothing. Check a recipient's current access
   before sending private data.
6. **Finish atomically.** Use the same operation path as `/app/execute`. In the open transaction
   [returned by the operation](../../crates/atom-app/src/operations.rs), mark the job complete only if the attempt
   still owns the live claim. If that update fails, roll back the operation. Commit completion, writes, follow-up
   jobs and events together. Retry keys expire after a day, and a job has to survive a longer outage, so do not rely
   on them.
7. **Recover.** On failure, roll back and record the failure against the current claim. Back off on transient errors,
   then keep exhausted jobs for inspection. Missing permission or a removed declaration fails visibly. Authorize
   listing (`GET /app/jobs`) and manual retry separately, expose both in the console and prune finished history in
   bounded batches.

What a waiting job does when its world changes:

| Change | The job |
| --- | --- |
| Its record is deleted | Ends without running |
| Its tenant is inactive or frozen | Waits, uses no attempts, and goes on when the tenant is active again |
| Its tenant is deleted | Ends without running |
| Its declaration or permission is gone | Fails visibly and can be run again |

### Recurring work

Recurring work follows once one-off jobs pass.

- **For each tenant:** `every`, with `at` for the time of day. Times are in UTC, and `at` is midnight when left out. Enforce
  uniqueness per declaration, tenant and scheduled instant across processes. Coalesce missed runs into one after
  downtime.
- **For each record:** when people set the schedule, such as a weekly report or a reminder in their own time zone, an
  operation works out the next time from the record and schedules its own next run, in the transaction of this
  one. Atom needs no calendar language for it.
- **More than one call can do:** stay within the operation limits of 100 writes and five seconds. Let an operation
  signal that a bounded batch made progress and more remains. Commit the batch and one continuation together, then
  yield to other work. Each batch selects the next records still due. Stop when none remain and fail a continuation
  that makes no progress. Avoid creating a job for every row in a large scan.

### No endless loops

Atom cannot know in advance what an operation will write, so there are two guards:

1. **Before it runs.** `atom check` refuses a circle of named triggers of any length: a job that runs what starts it, or
   A that starts B that starts A.
2. **While it runs.** Work started by a caller or by the clock is step 1. A job caused by a job is one step further. At a
   limit, ten to begin with, the next job is kept as failed and names the chain. A job scheduled for at least a minute
   later starts at 1 again, so a record can keep its own schedule. A continuation that makes progress is no step.

This limits how deep a chain goes and not how wide. A job that creates many records can still start many jobs before
the limit. Measure that before adding quotas.

### Open

- **Scheduling a record again.** Whether it moves the job that waits for the same declaration and record, or adds another.
  Moving it is simpler for an app: a changed date leaves nothing behind. Decide before step 3.

**Exit tests.** Two unrelated apps run with `atom run` on SQLite alone: `examples/shop` returns unpaid reservations to
stock, and `examples/lending` marks 500 loans overdue. Update the guides. On both databases:

- Exercise rollback, duplicate submissions, changed dates, each row of the table above, denied jobs and manual retry.
- Stop Atom before and after completion and recover after retry-key cleanup. Verify one committed effect per batch.
- Race two PostgreSQL processes for a due time, and expire a claim while the first worker is still running. Its late
  result must roll back.
- Refuse a circle of two triggers, and stop one that only the code makes. Let a record with a schedule of its own
  run more often than the step limit.
- Refuse to enqueue a record that the operation neither read nor wrote, and one of another tenant.
- Measure [the workloads below](#performance).

## M88 · Functions that call other services

```toml
[secrets]                         # names and types only
APP_PAY_KEY = "String"
APP_PAY_WEBHOOK_KEY = "String"
APP_MAIL_KEY = "String"

[functions."Order.checkout"]      # called by a person, on a record
result = { url = "String" }
handler = "functions/checkout.ts#checkout"
secrets = ["APP_PAY_KEY"]
hosts = ["api.pay.example"]

[functions.payment]               # called from outside: checks the signature, then asks for the current state
hook = true
role = "shop-payments"
handler = "functions/payment.ts#heard"
secrets = ["APP_PAY_WEBHOOK_KEY", "APP_PAY_KEY"]
hosts = ["api.pay.example"]

[jobs.send_receipt]               # only this part needs M87
after = "Order.pay"               # returns the paid order
run = "functions/receipt.ts#send"
role = "shop-mail"
secrets = ["APP_MAIL_KEY"]
hosts = ["api.mail.example"]
```

An operation may start again after a conflict. On SQLite it holds the only writer. A payment request inside it could
run twice and make every other write wait for the provider. Keep the distinction simple.

| | Operation | Function |
| --- | --- | --- |
| Transaction | One for the whole call | Each operation it calls commits separately |
| Reads | Authorized in the transaction | Authorized on each call |
| Writes | Directly under the rules | Through an authorized operation |
| External calls | None | HTTPS to hosts granted to this handler |
| Retries | Atom may retry a conflict | No automatic replay of a direct call. Jobs can run again |

Run trusted application code in QuickJS alongside Atom, close to its database. The process also holds Atom's signing
keys. Hosting mutually untrusted projects requires isolation at the hosting boundary. Start without npm packages or
another runtime. Provide HTTP requests and responses, headers, URLs, form, text and binary encoding, JSON, signature
verification, time and invocation metadata. Atom knows no provider: what is special about one stays in the app's
code. Try two providers of different kinds before expanding that surface.

**Calls and webhooks can ship before jobs.**

1. **Declare.** Check the handler and its [typed result](#typed-results-and-aggregates). Generate `atom.d.ts` with just
   the secrets granted to that handler. Default to no secrets and no outbound hosts. Treat wider grants, including
   access to an existing secret, as changes requiring review in `atom release`. Values come from the environment, as
   those of settings do. Keep them out of project files, generated clients, answers, events and logs.
2. **Call.** A model function is a Cedar action through `/app/execute`, shared across REST, GraphQL, MCP and generated
   clients. Carry the caller's identity, tenant, token limits and read-only restrictions through every nested call.
   An agent acts as itself. Use a named operation for any extra authority permitted by the app's policies.
3. **Call out.** Atom enforces HTTPS, the handler's host list and address restrictions on every connection and redirect.
   Refuse internal addresses unless explicitly granted. Bound request and response sizes and cancel outstanding work
   on timeout. Start with 30 seconds per call, 60 per job and 64 MB per engine. Bound total concurrency and buffering
   separately from the 32 operation slots. Hold no database connection while waiting for HTTP.
4. **Receive.** `POST /app/hooks/<name>` provides the raw body, headers and signature verification helpers. Verify the
   provider before allowing service actions. Resolve the tenant from trusted app state. Use the webhook's scoped
   service identity. Deduplicate the provider's event id in the operation that records the effect. When notifications
   may be late or out of order, ask the provider for the current state.
5. **Run in the background.** M87 supplies the service identity, tenant, job id, attempt and step. Direct calls have an
   invocation id, stable across retries with the same caller and request key. Give the handler a stable id for each
   logical effect and a separate attempt number. A provider may ignore or expire a key. After an ambiguous result,
   check the provider's state before repeating the effect. If it cannot be established, surface the uncertainty for
   review. External effects are outside Atom's commit guarantee.

**Exit tests.** Use stand-ins for the providers, in two unrelated apps on both databases: a called function with a
signed webhook, and a background message. Verify one recorded effect for duplicate and reordered notifications, and
no writes on a bad signature. Stop after a provider succeeds and before recording the outcome. Test recovery with and
without provider deduplication. Exercise a scoped agent, a revoked recipient and a foreign tenant. Refuse access to
another handler's secrets or hosts, including through redirects. Check redaction and
[performance under slow providers](#performance).

## M89 · Jobs for your own server

```toml
[jobs.render_report]             # no run: an external worker takes it
after = "Report.request"
role = "report-worker"
```

Reuse M87's table and claims. An external worker needs no public endpoint. It authenticates as itself, with the
declared role. Check tenant, service permissions and token scope on every call.

1. **Take.** `POST /app/jobs/take` can wait for work. Release the connection and transaction before waiting. Return a
   stable job id, the target and tenant, a fresh claim id and its expiry. An external cleanup job may follow deletion if
   the id alone suffices.
2. **Keep or finish.** `keep`, `done` and `fail` require the same worker and live claim. An expired or replaced claim
   cannot renew, complete or fail the new attempt. External workers can see the same job again and must reconcile
   effects by job id, independently of the claim.
3. **Carry the step.** Writes that name the job and its live claim count as caused by it, so that
   [the limit on chains](#no-endless-loops) holds. Without them Atom sees an ordinary caller, and the guide says so.
4. **Clients.** Provide the four calls in TypeScript and Go, which also send the job and claim with each write. Other
   languages use REST. Document recovery, including a worker that loses its claim during external work.

**Exit tests.** Two small workers for unrelated apps, one in TypeScript and one in Go, and neither keeps a queue of its
own. One handles a schedule that is kept in a record. Kill a worker, reassign the job and reject all three late calls
from the first attempt. Stop a chain that goes through a worker. Revoke a worker's access and verify that an
unauthorized caller cannot learn which jobs are waiting.

## Performance

Use the [M78 baseline](../development/runtime-baseline.md) and repeat the comparisons on both databases. Report p50, p95,
throughput and statements alongside the measurements below. Check foreground requests against run-to-run variation and
report how long background work took to finish.

| Workload | Measure |
| --- | --- |
| No jobs, then a write scheduling one job | Idle CPU, allocations, added statements and write latency |
| 100,000 future jobs and one due | Query plan, rows examined and time to start the due job |
| 10,000 tenants due together, then one tenant with a backlog | Drain time, oldest waiting job, unrelated tenants' latency and SQLite writer waits |
| One job that creates 100 records which each start a job | Drain time and other tenants' latency |
| Idle external workers waiting for work | CPU, database connections held and progress with a pool of one |
| Slow HTTP providers at capacity | Total memory including buffers, thread count, cancellation and foreground operation latency |
| Restart under load, repeated failures and months of finished history | Recovery time, retry rate, table and index growth, cleanup cost and replay after restore |

Start with bounded batches and concurrency. Add tenant-specific scheduling or quotas only if the fairness measurements
justify them.

## Log

- **1 January 2027.** Designed and parked. Jobs wait in Atom's database and not in a broker. Functions run in Atom's own
  TypeScript engine: a second runtime beside it was considered and dropped. Atom gets a clock of its own, where the
  roadmap had wanted a worker outside it first. Started the same day, before M84 ships.
- **1 January 2027, typed results.** `/app/execute` answers `{"result": …}` for every operation, where it had been the `id` of
  one record: one shape for a value, several values and the answer of a function later. `write_keys` needed no
  migration. It already keeps the answer as a JSON list, and the answer of an operation is a list of one, so keys from
  before the change still hold. A result has 64 KB at most. `exists` is a list that stops at the first record: among
  100,000 it adds [nothing that can be measured](../development/runtime-baseline.md). The history of a call names the records it wrote and no
  longer its result, which may hold values that not everyone with access to the history may read.
- **1 January 2027, a call sent again.** The caller must still belong to the tenant, and their token must still cover the
  operation on that record. The rule itself is not asked again: most operations change the state that allowed
  them, such as a draft that is approved once. They get what they were already given, for a day.

# Jobs and functions

**Built on 1 January 2027**, in the order of work below. Status is kept in the
[roadmap](MASTER-PLAN.md#jobs-and-functions), and what was decided on the way in the [log](#log).

Implemented, and being qualified: reviewed in several rounds and [measured](../development/runtime-baseline.md#jobs) on both databases. Not shown yet:

- A day of real work: nothing ran for longer than some minutes.
- A real payment or mail service. The tests have one of their own that is slow, fails or hangs up.
- A machine that loses its power. A test kills the process of Atom's worker while it works, and counts what each job did.
- One tenant's backlog beside others that wait. They come after it, and how to share is open.
- A backup restored in the middle of work. What was done since it was made is done again; the guide says what to do about that.

Before this, an app's own code ran in Atom only as an operation, in one transaction with no network access. An app that
needed mail, a payment, a webhook, a reminder or a daily run had to write a server, with a queue and a clock of
its own.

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

**Done on 1 January 2027.** [How to use them](../../docs/content/docs/guide/jobs.mdx). What was decided is in the
[log](#log).

Three declarations, from three unrelated apps:

```toml
[jobs.release_hold]              # follows a write
after = "Reservation.create"
delay = "15m"
run = "Reservation.release"
role = "shop-jobs"

[jobs.publish_post]              # started by an operation: jobs.enqueue, jobs.schedule
run = "Post.publish"
role = "editorial-jobs"

[jobs.mark_overdue]              # once for each active tenant
every = "1d"
at = "02:00"
run = "Company.mark_overdue"
role = "lending-jobs"
```

### How it works

1. **One row for each job and record**, in the table `jobs`, written in the transaction of its cause. Starting it again
   moves the row. Done, it is deleted in the transaction of the operation that did it, and the history has what it
   did. Application data stays in the record.
2. **Claim.** A worker in each process takes up to four at once: a short transaction sets a claim id and moves the due
   time to the end of the claim, 90 seconds later. An operation ends within five seconds and a function within 60. Functions
   have 16 places of their own, so that a slow provider does not hold up operations.
3. **Run.** The same path as `/app/execute`, as a service account with the declared platform role, which Atom makes as it
   starts. Nothing is allowed to it until a rule names the role. Its last statement deletes the row where the claim is
   still its own. If that finds none, everything rolls back: of two that run one job, one lasts.
4. **Recover.** A conflict or an error is tried again after 10 seconds, three times longer each time up to six hours,
   12 times in all. A refusal is an answer, and is kept as failed at once. What failed is kept for 30 days, listed by
   `GET /app/jobs` and run again with `POST /app/jobs/retry`, in the console and over MCP.
5. **The clock** of a job with `every` is a row too. When it is due, one statement starts the job in each active tenant and
   moves the clock to its next time, however many were missed. Processes race for the move, and one wins.

| Change while it waits | The job |
| --- | --- |
| Its record is deleted | Ends without running |
| Its tenant is inactive or frozen | Waits, uses no attempts, and goes on when the tenant is active again |
| Its tenant is deleted | Waits too, as the tenant can be brought back. Is deleted when the tenant is purged |
| Its declaration or permission is gone | Is shown as failed, and can run again once that is back |

### No endless loops

Atom cannot know in advance what an operation will write, so there are two guards:

1. **Before it runs.** `atom check` refuses a circle of named triggers of any length.
2. **While it runs.** Work started by a caller or by the clock is step 1, and a job caused by a job is one further. After
   ten, the next is kept as failed. One that runs at least a minute later starts at 1 again, so a record can keep its
   own schedule. A job that starts itself on its own record, after it wrote something, is no step: that is how a large
   tenant is done in batches.

This limits how deep a chain goes and not how wide.

**Tested** on both databases in `m87_jobs`: rollback, duplicate submissions, changed dates, each row of the table above,
denied jobs, manual retry, Atom stopping half way, several runners at once, two that run one job, both guards, 500
records in batches, and a clock that was missed for three days. `examples/shop` and `examples/lending` each have a job.

## M88 · Functions that call other services

**Done on 1 January 2027.** [How to use them](../../docs/content/docs/guide/functions.mdx). What was decided is in the
[log](#log).

```toml
[functions."Order.checkout"]      # called by a person, or by a job, on a record
result = { url = "String" }
handler = "operations/pay.ts#checkout"
hosts = ["api.pay.example"]
secrets = ["APP_PAY_KEY"]         # the list is the declaration: names only

[hooks.payment]                   # called by another service, at /app/hooks/payment
role = "shop-payments"
handler = "operations/pay.ts#heard"
secrets = ["APP_PAY_SIGNS"]

[functions."Order.send_receipt"]
result = "Bool"
handler = "operations/receipt.ts#send"
hosts = ["api.mail.example"]
secrets = ["APP_MAIL_KEY"]

[jobs.send_receipt]
run = "Order.send_receipt"
role = "shop-mail"
```

An operation may start again after a conflict. On SQLite it holds the only writer. A payment request inside it could
run twice and make every other write wait for the provider. So there are two kinds of code:

| | Operation | Function |
| --- | --- | --- |
| Transaction | One for the whole call | Each operation it runs commits by itself |
| Reads | Authorized in the transaction | Authorized on each call |
| Writes | Directly under the rules | Through an authorized operation |
| External calls | None | HTTPS to the hosts declared for this code |
| Tried again | By Atom, after a conflict | By a job, or by its caller, with the same id |

Functions are trusted code of the app, in QuickJS alongside Atom, in the process that holds Atom's signing keys.
Hosting mutually untrusted projects requires isolation at the hosting boundary. There are no npm packages and there is
no other runtime. Atom knows no provider: what is special about one stays in the app's code.

### How it works

1. **Declare.** `atom check` reads the declarations and makes the types, with just the secrets and hosts of each. A new host,
   secret or hook, and changed code of a hook, wait for a person in `atom release`. Atom does not start while a
   secret is missing.
2. **Call.** A function is a Cedar action on a record, through `/app/execute`, GraphQL, MCP and the typed clients. The
   caller's identity, tenant and token limits hold for everything it reads and runs. Rules know it as `context.function`.
3. **Call out.** HTTPS to declared hosts at public addresses, no redirects, sizes and time bounded. `ATOM_APP_LOCAL_HOSTS` opens a
   host on Atom's own network, and only who runs Atom can set it.
4. **Receive.** A hook gets the raw body and the headers, checks the signature itself and acts as the service account of its role. It
   finds a record by its id or by a field, in any tenant, and the rules then decide in the tenant of that record.
5. **Try again.** `id` stays the same for each attempt of a job and for a call sent again under its `retry_key`. Code
   makes the keys for a provider from it. No answer is told apart from an error answer. External effects are outside
   Atom's commit guarantee, and the guide says how to live with that.

## M89 · Jobs for your own server

**Done on 1 January 2027.** [How to use them](../../docs/content/docs/guide/workers.mdx). What was decided is in the
[log](#log).

```toml
[jobs.render_report]             # on, and no run: a server of the app's own takes it
after = "Report.create"
on = "Report"
role = "report-worker"
```

It uses M87's table and claims, and its table needed no change. The server needs no public endpoint. It authenticates as
itself and holds the declared role. Atom asks for the role, the tenant and the scope of the token on every call.

1. **Take.** `POST /app/jobs/take` answers with one job: its record and tenant, a `run` that stays the same for each
   attempt, a claim and when that ends. It waits up to 20 seconds for one and holds no connection while it does.
2. **Keep or finish.** `keep`, `done` and `fail` take the claim, from the same account only. One that ended or was replaced
   gets a 409 from all three, and the next attempt is not touched. A server can see a job again, and makes its effects count
   once by `run`.
3. **Carry the step.** A write with the claim in the header `atom-job` counts as caused by the job: the history names it,
   [the limit on chains](#no-endless-loops) holds, and a late one is refused. Without the header Atom sees an ordinary caller.
4. **Clients.** In TypeScript and Go, `work` takes the jobs, keeps them, ends them and sends the header with what the job
   writes. Other languages have the four calls, which `atom openapi` describes with the names of the app's jobs.

**Proved by** `m89_workers.rs` on both databases, with an app that cuts films: a job goes on to another server and all late calls
of the first are refused, a chain through servers ends at ten, a revoked role and an unauthorized caller learn nothing, and a
time that the app's code gives. `scripts/clients.mjs` has a worker in each language print labels for the shop on a running
Atom.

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

**Measured**, all but the allocations of an app that has no jobs, which starts no worker. The figures are in
[the baseline](../development/runtime-baseline.md#a-backlog-failures-and-a-stop). One of them asks for a decision: behind 5,000 jobs
of one tenant, a job of another waits until they are done, 14 s on PostgreSQL and 58 s on SQLite. Writes of people do not.
Nothing was built for it. If an app has such tenants, the simplest step is to take the next job from the tenant that has the
fewest running.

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
- **1 January 2027, jobs.**
  - *Starting a job again moves it.* One row for each job and record leaves nothing behind when a date changes, and makes
    a duplicate impossible without a key. An app that wants two runs has two jobs.
  - *A job that is done is deleted.* The plan was to keep and prune finished ones. The audit log already has each run, with
    the job and who started it, so a second history would say the same.
  - *No call of its own for "there is more".* An operation enqueues its own job for its own record. That is no step if it wrote
    something, and a step if it did not, so one that makes no progress ends at ten.
  - *The claim is checked last, and deletes the row.* The operation then takes its locks in the same order as a request. Checked
    first, a job and a request on one record could wait for each other.
  - *A refusal is not tried again.* The rules and `fail` would say the same in an hour. Somebody has to change something.
  - *Each role has one service account*, made as Atom starts by the same code as the bootstrap file, without credentials.
    `atom-admin` is refused: the rules of an app give that role too much.
  - *Listing is for who keeps Atom*, not for a tenant's admins: what went wrong names code and fields. An app that shows its
    people what waits keeps that on a record.
  - *A new or changed job waits for a person in `atom release`*: it acts with a role, and nobody asks for it each time.
  - *Tests call the operation as the service.* A `[[call]]` that starts jobs says nothing about them yet. Add that when an app
    needs it.
  - *One look for each job's tenant.* With `OR EXISTS`, PostgreSQL read all tenants each time it took a job. A subquery for each
    row took 10,000 tenants from 174 to 614 jobs a second.
- **1 January 2027, functions and hooks.**
  - *A function is an operation with hosts and secrets*, and not a second concept: the same action, call, types, tests of its
    rules and place in Studio. Only its transaction is missing, and with it everything that writes.
  - *No `[secrets]` table.* Each name would be written twice. The `secrets` of a function declare it, and `[settings]` may not have
    the same name.
  - *Hooks have a table of their own*, where the plan had `hook = true` on a function. A hook has no record, no tenant, no
    input and no caller, and takes a role instead.
  - *The code stays in `operations/`.* A payment is a function, a hook and an operation that belong together in one file.
  - *A call that ended is answered as before under its `retry_key`.* The typed clients send a call again by themselves when they
    get no answer, and a second run would ask for a second payment page. One that failed is tried again with the same id.
  - *No redirects, not even to a declared host.* APIs hardly use them, and following one can send a secret to where nobody
    meant it to go. The 3xx is an answer, and code can send a request to its address.
  - *A caller who goes does not stop a function.* It may have taken the money and not written it down yet.
  - *No job follows a function.* A function can be tried again and ends in no transaction, so nothing could start the job exactly
    once. The operation that it runs at its end can.
  - *`after` starts a job at each call*, also of an operation that found nothing to do. Tried on a shop, a payment that was
    told twice sent two receipts. The guides now start the mail in the code of the operation, where something changed.
  - *The examples have no functions.* A secret that is not set would keep `atom run` from starting them. The guide shows a shop with
    a payment and a receipt, tried on a running Atom with a stand-in, and the tests have a clinic and its laboratory.
  - *`[[call]]` calls no function*, so that a test never sends a request to anybody.
- **1 January 2027, jobs for your own server.**
  - *`on` in place of `run`.* The proposal had neither, and then nothing said what record the server gets when the code or the clock
    starts the job. A job has one of the two, so a forgotten `run` is still an error.
  - *One claim, as text, for everything.* It is the body of `keep`, `done` and `fail` and the value of the header. Atom keeps only a
    hash of it with the account, so it is of no use to another account, or to who reads the table.
  - *Atom makes no account for these.* The server has one, with a token that its owner can replace.
  - *Who waits stands in line, and only the first looks.* A hundred servers that wait ask the database once a second, and not a
    hundred times. Who does not wait does not stand there: at first they did, and were told "none" while there was work.
  - *No job of this kind over MCP or GraphQL.* They are for a program that runs for days. An agent would pay for four more tools
    in every conversation. A write over `/app/graphql` can carry the header.
  - *A job ends with its record*, also for a server. The plan had thought of a cleanup job that follows the deletion. The event of the
    deletion is there for that, and a job without a record would need rules of its own.
  - *`done` is in the history*, as `app.job.done`. What Atom runs is there as the operation. Here the work itself is outside, and its
    end is all that Atom sees.
  - *The clients write no key by themselves.* The order of a job's writes can differ between attempts, and a key that fits another
    write would hide it. The guide gives the `run` as the key.
- **1 January 2027, measured again.** The plan's table of workloads had gaps, and the load tool now has them as `--only backlog`.
  - *PostgreSQL kept a bad plan.* It plans the claim of a job once for each connection, when few jobs wait, and then read and
    sorted all that were due to hand out one: 10 ms with 4,000 of them. The first benchmark hid it with an `ANALYZE` after
    it filled the table. The claim now turns sorting off, so that PostgreSQL goes through the jobs in the order of their time.
  - *A claim does not wait for the disk.* A process gives out one claim after another, and each waited 2.5 ms for its commit. When
    the database stops and loses a claim, the job is free again, as when a claim ends. What the job does is
    committed as any write. With both changes, 4,000 jobs of one tenant take 7 s where they took 23 to 34.
  - *Old failures are forgotten until none is left.* It was a thousand an hour, and more could fail than that.
- **1 January 2027, a review.** Another agent read the last twelve commits. Each finding was tried with a test first.
  - *An answer is for who got it, and the way they got it.* A rule may allow an operation only to a function. Its answer was kept
    under a key that left the function out, so the caller could have it with the same call under the same key. That is a
    409 now. What stays as decided: the same call of the same caller is answered for a day without asking the rule again.
  - *A claim is looked at last, in the transaction of the write.* It was looked at before, for a server's writes and for those of a
    function that a job runs. A write that began in time could then end after another server had the job.
  - *A function takes its key before it does anything.* Two calls under one key could both order at the other service, and
    the second learned of it afterwards. The key is taken in a write of its own, so no transaction waits for the service. One that stops
    half way holds it for as long as a request may take and ten seconds more.
  - *Who sends a call again waits for the first.* A 409 would have the typed clients, which send a call again by themselves, report
    an error for something that went well.
  - *The whole run goes on without its caller*, with its place among the 64, its entry in the history and its answer. Only the
    code did, and the same call then ran again.
  - *The `run` of a job is a random id, kept with it.* It was made of the time of the start, which SQLite has in milliseconds, so
    two starts could be one to a payment service.
  - *One index on the name and the time, in place of one on the time.* Without the statistics of `ANALYZE`, which a new app does not have,
    SQLite read all 100,000 jobs that wait for later each time it looked for one: 97 ms. PostgreSQL passed over
    100,000 due jobs of others in 11 to 19 ms. Now each claim asks for the first of each name, and takes at most 0.3 ms in
    all of these cases on both. An insert costs the same as before.
  - *The look for work is planned each time.* PostgreSQL kept the plan it made when the table was empty, which reads all of it.
  - *The caller of a `[[call]]` is a fixture of its kind.* Atom knows a caller by the id alone, so `service:11` ran as the
    person 11 and the test passed. `atom check` refuses it now, and a caller that is no fixture.
  - *The job of a deleted tenant waits*, as that of a frozen one. A tenant can be brought back, and its work with it. The plan had said
    that it is deleted. It is, when the tenant is purged.
  - *A job that goes on with itself has no limit.* Any write lets it, and Atom cannot tell progress from the same write again. The
    metric shows one that never ends, and the guide says so. A limit would stop a long batch that is right.
- **1 January 2027, SQLite on a disk.** The first figures were taken with the file in memory, where a write is too short for
  others to wait. On a disk a person's write failed after 30 seconds, while jobs wrote one after another.
  - *Write transactions take turns, and the rest looks each millisecond.* SQLite has a waiting write look again ever later, at last ten times
    a second, and it misses the short pauses of the others. A queue alone made the few writes outside a transaction wait
    up to 3.1 s, and looking each millisecond alone had readers wait for a connection. With both, the longest wait for a write went
    from 5.6 s to 0.1 s, and the median read from 9 ms to 0.2 ms, beside four who write without a pause.
  - *No connection in time is a 503*, as a busy database always was. It was a 500, which tells a client not to ask again.
  - *A job's claim waits for the disk on SQLite*, and so a job is two commits: 74 jobs a second where PostgreSQL does 345. SQLite can
    leave out that wait only for a whole connection, and one given back to the pool like that could lose a later write.
- **2 January 2027, a second review**, of all 23 commits. Each finding was tried on both databases first. All held but one.
  - *A key that is sent for a job is the job's*, with its record, and not the account's. Two servers may sign in as two accounts. The guide
    gave them `job.run` as the key, and each had that key to itself: what both wrote counted twice. The key is not bound to the run:
    `job.run` tells runs apart by itself, and a key of the server's own still holds from one run to the next.
  - *A token for something else is another request.* The answer of an operation has what its code read, and a narrower token of
    the same person was told it. The scopes are now part of what a key stands for, so that is a 409, and nothing is done again. Servers
    that do a job are told each other's answers: the claim stands for them, as their tokens may differ.
  - *A write that began in time may end after its claim*, if nobody else has the job by then. This is the one that stays. The next
    server sees what was written, and the same key tells it so. A check of the time would refuse finished work, and the time can pass
    between that check and the commit too.
  - *A claim ends with its record*, when somebody deletes it while a server has the job. The server could go on for hours: its `keep`, and
    what it wrote elsewhere for the job, still went through. Both are a 409 now. `done` and `fail` are heard: to delete the record may have
    been the job. This is looked at as the call comes in, and not with a lock, so a write that is under way while the record goes may last.
  - *That a job failed, and the event of it, are one commit*, also where Atom runs it itself. They were two: a stop between them
    left a job that failed and nobody who was told.
  - *A release counts the calls.* It asked whether one failed, and an image that told of none passed. What comes back now has to be every
    call of the tests, in order, or none of them was made.
  - *`context.function` is Atom's for who asks, too.* A client could ask `check` and `explain` as if a function ran, and was told that it
    may. It never could write so.
  - *A server of one tenant looks at that tenant's jobs alone.* It passed by the due ones of all others, 105 ms on SQLite beside 100,000 of
    them, and now 0.4 ms. The tenant has its own condition and an index, in place of the one that only its deletion used.
  - *A process that is killed is now a test.* These pages said that one was, and it was not: the measurement stopped the worker inside a
    process that went on, so that its transactions were undone in good order. The test starts a process of its own with the
    worker, kills it three times between what a job writes and its end, and starts it again. Whole jobs alone were there after each kill, and
    in the end each of 60 had run once, with one event, on both databases.
- **2 January 2027, a third review**, of the corrections after the second. Each finding was tried on both databases first.
  - *The keys of a job are its run's, and last as long as it.* They were forgotten after a day, as all keys. The attempts of a job take
    27 hours, and who keeps Atom may have it run again for 30 days, so a write counted twice. Now they go when the job does. This
    takes back that a key of the server's own holds from one run to the next: a job that is started anew is to be done anew.
  - *What ends a job is decided in one place*, `atom-app/src/jobs.rs`, which tells failed, tried again and lost apart. Four
    mistakes came of deciding it in several. A server's write dropped a job that the app no longer declared, or that was on a deleted
    tenant: both wait, as planned. A chain that ends at its limit failed without an event. `fail` from a server that had lost the job was
    answered as if it had been heard, and is a 409 now. On PostgreSQL, the cleanup of old failures could delete one that
    somebody was starting again at that moment.
  - *A function called again is answered like an operation*, also when what it did means that the rules allow it no more. It was a 403. The
    tenant and the token are asked, and nothing is run.
  - *A time after the year 9999 is refused.* That is a time in milliseconds, which SQLite, where times are text, took for one long ago.
  - *`atom test` fails when the calls could not be made.* It said so and ended well, and a script does not read. `--no-calls` leaves
    them out on purpose.
  - *The look for one tenant's jobs leaves PostgreSQL one index.* With statistics from before a backlog it took the other and passed by
    the jobs of all tenants, 12 to 22 ms beside 100,000, until they were renewed. A partial index did not change that.
- **2 January 2027, a fourth review**, of the corrections after the third. It found four mistakes, and each is fixed with a test, or a
  look at the query plan.
  - *A time that is refused ends the operation*, as any refusal. It was looked at too early: code in Rust that went on after it kept what it had
    written.
  - *Of two starts of one job on one record the last counts.* One at the end of a chain that the code then moved to later was told as
    failed, and was not.
  - *Another request under the key of a call that stopped half way* is a 409 again. It was taken for the same call, and waited for.
  - *The keys of jobs are looked up in one pass.* With 250,000 jobs, PostgreSQL went through all of them for each old key: 6.7 s for 128 keys,
    and 33 ms now. An index on the run was left out. It would make each start and claim of a job write more, for a
    cleanup that has the time. SQLite keeps its own query, which reads the jobs once.
- **2 January 2027, measured on mains power.** The corrections of the last reviews made nothing slower. It showed one more fault, older than
  they are: with 500,000 failures that PostgreSQL had not counted yet, each look for a job that is due read the whole table, 50 ms. It asks
  in the order of the index now, 0.6 ms. The load tool measures the long waits of writers as well: on SQLite 186 ms at most in
  30 seconds, beside four who write without a pause.

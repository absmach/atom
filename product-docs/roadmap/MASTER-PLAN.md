# Atom v2 roadmap

This is the active plan for Atom and Proton, updated 2 January 2027, and the one place that says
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

**Atom stays independent of any example.** Judge changes by the workload shapes below. Check new
abstractions and reusable query strategies against two unrelated schemas. For a fix or infrastructure
change, reproduce the affected case directly. No example app sets a runtime limit, index or target.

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
| Done | [M83](#m83--graphql-for-each-app) · GraphQL for each app | A nested screen is one typed request, made from the app's own models, and the generic `appList` kind of GraphQL is gone | Done, 29 December 2026: `POST /app/graphql`, made from the models, and `related` in `/app/list` and `/app/get`. [How it works](../../docs/content/docs/guide/graphql.mdx) |
| Next | [M84](#m84--ready-for-a-stable-release) · Ready for a stable release | The same call means the same over every API, a redeployed rule is the one that runs, nothing untested is published, and an upgrade and a restore of the exact candidate were rehearsed | Its nine steps are done, and rc.9 is the candidate. Of the list before the release a part is left |
| After M84 | [M82](#m82--know-who-acted-and-see-it-at-once) · Know who acted | Studio and an app's pages never show or do something as another person than they say, and a changed rule runs in about a second | Its first three steps, which a stable release waited for, and the sixth, a changed rule within 1.5 s, are done |
| Done | [M80](#m80--try-the-app-as-anyone) · Try the app as anyone | A developer opens the running app as any sample person in two clicks, and the canvas shows every screen of the app | Done, 28 December 2026: a Run tab with the people and the log, and every screen on the canvas |
| Done | [M81](#m81--view-as-a-user-in-production) · View as a user in production | A superadmin (`atom-admin`) sees what a user sees for a few minutes, can change nothing, and history names both | Done, 29 December 2026: `POST /auth/view-as`, off by default, and **View as** in the console. [How it works](../../docs/content/docs/operations/view-as.mdx) |
| Done | M85 · Sign in with Atom | Claude connects to `/mcp` with a sign-in instead of a token, and people sign in to other apps with their account here | Done, 30 December 2026: OAuth 2.1 and OpenID Connect, off by default. No single sign-out, no registration by the app itself, and `ES256` ID tokens alone, so no OpenID certification yet. [How it works](../../docs/content/docs/authentication/sign-in-with-atom.mdx) |
| 1 | [M78](#m78--a-fast-and-measured-runtime) · Runtime | Broker waits hold no database transaction and the runtime has a reproducible baseline | Done, 27 December 2026. [Baseline](../development/runtime-baseline.md) |
| 2 | [M73](#m73--transactional-operations) · Operations | A business step is one authorized transaction that is safe to retry | Groups of writes are atomic (`/app/write`). Retry keys and relative changes are done. An app's own code runs in Atom, in TypeScript or Rust (`/app/execute`) |
| 3 | [M74](#m74--one-query-model) · Queries | A screen or a report takes one authorized request | One record by id, chosen fields, and summaries (`/app/summary`). Related records came with M83. A list brings the ids in a set, and says what may be done with each record. Several sort fields wait for a need |
| 4 | [M75](#m75--typed-contract-and-clients) · Clients | A wrong field fails while developing | Done, 28 December 2026: `atom client` writes typed clients in TypeScript and Go, `atom openapi` describes the API for the rest |
| 5 | [M76](#m76--upgrade-and-recovery) · Recovery | An upgrade and a restore are rehearsed on real amounts of data | Done: rehearsed at 1M records, restore is documented, `atom migrate --database` says what an upgrade will block |
| 6 | [M77](#m77--delegated-agents) · Delegation | An agent acts for a person within limits, and history names both | Agent identities and scoped tokens |
| Beside 1 and 2 | [M79](#m79--release-gate) · Release gate | CI requires reviewed access changes and passing checks | `atom release` does. `--keep` turns a counterexample into a test, and tests call operations |
| Beside 1 and 2 | [First app](#first-app-without-an-agent) | A new developer sees the effect of a policy change in five minutes | `atom new` writes `examples/first-app` with a UI that works, and the guide goes through it. Trying it with someone new is left |
| After First app | [Browser playground](#browser-playground-with-webassembly) | A visitor changes a rule and sees which records each person can read without installing Atom | Proton compiled the shop example and generated SQL in Wasm. Browser execution of SQL and the playground are planned |
| Done | [Typed results and aggregates](JOBS-AND-FUNCTIONS.md#typed-results-and-aggregates) · Follow-up to M73–M75 | An operation can count or sum what its caller may see and return a typed answer in one request | Done, 1 January 2027: `result` takes named values, and operations have `exists`, `count` and `summary` |
| Built, being qualified | [M87](JOBS-AND-FUNCTIONS.md#m87--jobs-that-run-operations) · Jobs that run operations | An operation can schedule work now or at a chosen time. A recurring job can finish a large tenant in batches | 1 January 2027, on both databases, with the console, Studio, MCP and the examples |
| Built, being qualified | [M88](JOBS-AND-FUNCTIONS.md#m88--functions-that-call-other-services) · Functions | An app takes a payment, sends mail and hears a webhook without a server of its own | 1 January 2027, on both databases, over every API, with Studio, MCP and the guides |
| Built, being qualified | [M89](JOBS-AND-FUNCTIONS.md#m89--jobs-for-your-own-server) · Jobs for your own server | A server beside Atom takes its work from Atom, and needs no queue of its own | 1 January 2027, on both databases, with the clients in TypeScript and Go, the console, Studio and the guides |

M72, safe writes, is done. So are the [shared core](archive/SHARED-CORE-PLAN.md) and the
[hardening](archive/HARDENING-PLAN.md).

What comes next, in this order: M84, the rest of M82, then the first app with someone new and the playground.
M77 builds on M73, and takes how history names both people from M81. Larger scale runs and further
optimization continue throughout.

[Jobs and functions](#jobs-and-functions) were built on 1 January 2027, beside M84 and in an order of
their own. Calls to operations in tests ([M79](#m79--release-gate)) and typed results are done. M87, M88 and M89 are implemented and
being qualified: reviewed in several rounds and measured, and no real app has run on them yet. [What is not shown](JOBS-AND-FUNCTIONS.md).

## M84 · Ready for a stable release

Stable means Atom, its console, Studio and the command line, run by whoever uses them, on both databases. Linux
comes first. A review of `58374cfb` on 29 December 2026 named ten things in the way. Two were the first three
steps of M82, and are done. The others follow here with what checking them changed. A stable release waits
for all of them.

1. **Null reaches an operation over GraphQL.** Done. An operation can tell an input that was left out from one
   that is `null`, and so does the fingerprint of a retry key. GraphQL dropped the null, so one call under one key
   was a conflict between REST and GraphQL, and a changed one was taken for a repeat.
2. **An operation may take an input named `revision`.** Done. Only the writes that have a revision read it.
3. **A redeployed rule runs.** Done. `atom deploy` writes a digest of what Atom reads as it starts (models, rules,
   `proton.toml`, code, migrations) as a label of the service, so Docker Compose starts Atom anew when it is
   another. `/health/ready` and the console's system status say the same digest.
4. **Nothing is published untested.** Done. One job publishes, and it waits for the Rust, frontend and contract
   workflows; the images are built beside them and handed to it. The tag `v2.0.0-rc.8` had a test that failed: no
   release and no image came of it.
5. **The tests run as anyone would run them.** Done. CI runs `cargo test` without a database, and compiles the
   integration tests without the feature `scripts`.
6. **Two fields never want one column.** Done: `P0180` names both fields, also where one is the compiler's own.
7. **"Ready" says for what.** Done. The guide has the missing step, and CI goes from `atom new` to a deployment
   (`scripts/redeploy.mjs`). `atom release --for postgres` asks for what `atom deploy` needs. Without it, the
   database is that of `proton.toml`, and the answer names it. Skipped proofs and operations that nothing
   called are listed and are not in the way.
8. **A backup has every file it names.** Done for the guide and in a test: a file that was replaced or deleted
   after the copy of the database is there for `ATOM_FILE_DELETION_GRACE_SECS`, an hour by default, and the guide
   says to set more when a backup takes longer. The rehearsal of a whole restore is below.
9. **The limits of GraphQL are what the guide says.** Done. 10,000 records are the most of a whole request. The
   guide says that each relation is a statement.

Atom's two GraphQL endpoints now refuse a mutation that is there twice under one name, by the same code.

Before the release, on the exact candidate, with a record of its commit, image and numbers:

- [ ] Rust, Proton, frontend and contract checks, `atom fuzz` and both databases pass.
- [ ] On a clean machine, the installer, `atom`, Studio and the image are one version. An app is made, run, queried
      over its typed GraphQL, and an operation called.
- [ ] A filled rc.7, the release before, is upgraded: sign-in, tenants, records, retry keys, files and rules are as
      before, and jobs start with the project that declares them. An upgrade that fails can be undone.
- [ ] A filled backup is restored: every file is there, and events that waited are sent. Jobs that waited or were
      under way are done once, and those that failed wait for a person. Time, and the last write that was kept, are
      written down.
- [ ] Speed in a release build against the last tag, for the same REST requests, and typed GraphQL against the same
      over REST.
- [ ] The first app, and two people side by side, in a browser with the packaged programs.
- [ ] The notes say what goes: the generic GraphQL fields, custom endpoints with their tables, JSON sent as
      text, and since rc.7 the answer of an operation that returns a record: `{"result": "…"}`, and not `{"id": "…"}`. They name only the platforms and integrations that were tried: Redis, AMQP, object stores, PKI with
      hardware keys, both architectures, macOS.

**Tried on 2 January 2027, before there is a candidate,** at `63e317d4` with the programs of rc.7 as they were published, 20,000
records and both databases. Each of it is to be done again on the candidate.

- *Upgrade.* Everyone saw what they saw before, with the sign-ins and tokens of rc.7. 200 calls sent again under
  their keys got their old answer and wrote nothing. Ready in 0.3 to 0.4 s. Killed 28 times on the way, it went on
  at the next start. rc.7 refuses the upgraded database, and runs on the backup made before.
- *Restore.* With up to 300 jobs in the copy, one of them under way and one that had failed: each of the others
  ran once, and the failed one waited. Each write that was answered before the backup began is in it, and each of
  about 21,000 events that waited was sent.
- *It found a mistake in the guide.* `.backup` of SQLite starts over with each write, and beside an app in use it did
  not end. In a transaction that reads first it takes as long as alone. Both pages say so now.

- *Access.* `atom fuzz` drew 60 worlds on SQLite and 25 on PostgreSQL for each of the 11 example apps: over 7 million
  decisions and a million writes, and none differed.
- *Speed.* The same as rc.7 for the same requests, and SQLite's writes with 16 clients are faster.
  [Figures](../development/runtime-baseline.md#against-the-release-before)

**On 2.0.0-rc.9**, of the same day, commit `fbd39a46`, with the server of the published image:

- *Upgrade and restore* went as above on both databases, this time with up to 640 jobs in the copy. A backup beside writes took
  0.55 s on PostgreSQL and 0.15 s on SQLite, and the restored one was ready in 0.2 to 0.5 s.
- *A first app* was made and proved with the published `atom`. Its 7 pages, for each role, opened in Chrome without a problem.
- *The installer*, by its public line on a fresh Ubuntu 24.04 in a container: `atom` and Studio are rc.9, and a new app is proved.
  Docker did not run there, so no app did, and Studio's window was not opened. Ubuntu's `npm` brings several hundred packages and
  a Node.js 18 that is too old for an app's UI: the setup should not install it.
- *Still open:* Studio on a clean machine, and two people side by side in a browser.
- *Speed and fuzzing* were not repeated: what runs in the server is the same as in the commit that was measured.

**Exit tests.** One table of calls, with inputs left out, null and given, answers alike over REST, GraphQL and MCP
on both databases: result, error code, one change and one set of events for a repeat. (`m84_same_call`; MCP says
why in text, without a code.) Deploy, change only a
rule, deploy again with the same image: the answer changes, the records stay, and a deployment without a change
restarts nothing. The same for a handler and a migration. A tag whose tests fail publishes nothing.

## M83 · GraphQL for each app

GraphQL in Atom knew nothing of the app: `appList(input: JSON)` answers JSON, so nobody got types or nested
records from it. Each app gets a GraphQL of its own instead, made from its models, at `/app/graphql`. Atom's own
GraphQL, for users, tenants and keys, stays at `/graphql` for the console.

1. **Related records in the engine.** A field to return may follow references several steps, as
   `item.owner.name`. `related` brings the records of a set or a reverse with each record, with a filter, a
   sort, a limit and related records of its own. It works in `/app/list`, `/app/get` and MCP as well. Every
   level is one statement however many records there are, all read in one snapshot. Each level passes the rules
   of its own model, and a filter can ask for one related record that meets several conditions (`has`).
   **Done.** Measured in a debug build, over 300,000 records: a page of 50 records takes 22 ms, and with the
   first 10 related ones of each 41 to 48 ms on PostgreSQL and 46 to 77 ms on SQLite, where 50 lists took more
   than a second. One record with 200,000 related ones, of which the caller may read five, takes 57 ms and
   281 ms, as a list of them does. The random worlds of `atom fuzz` compare related records with lists.
2. **Reads.** `items(filter, search, sort, first, after)` and `item(id)`, with types, enums, filters and
   sorts from the one description of the models that the clients come from. One request becomes one tree for
   the engine: no field asks the database by itself.
   **Done**, and so is the next step. A page of 50 records with 10 related ones each takes 54 to 61 ms on
   PostgreSQL and 59 to 90 ms on SQLite in a debug build, and the same over REST 50 to 66 ms and 56 to 85 ms.
   The schema is made when it is first asked for, in 0.18 s for 400 models, and nothing at the start.
3. **Writes and operations.** Create, update, delete and changes to a set are typed, and so is each
   operation (`itemReserve`). They are the same calls as over REST: retry keys, revisions, events, history and
   callouts included. The answer can read the record that was written.
4. **The generic fields go**, from `appModels` to `appExecute`. The MCP tools that ran on them call the same
   functions directly. Sharing, checks, summaries and groups of writes stay on REST and MCP.
   **Done.** A service that sent `appList` and the like to `/graphql` sends the same JSON to `/app/list`. Custom
   API endpoints, which put an address on a GraphQL request, are gone too: an operation does that, typed and
   in one transaction. Migration 022 drops their two tables.

Limits: a request reads 10,000 records at most, counted from its limits before each field runs, and follows
four steps in one direction. A superadmin who views as a user can read here and not write.

Left for later: `related` in the TypeScript and Go clients, summaries and sharing in GraphQL, and
subscriptions, which wait for [live updates](#left-until-something-needs-it).

**Exit tests.** On both databases: a nested answer equals what separate lists give each caller, record by
record, hidden fields, limits and order included. The number of statements stays the same for 1 and 200
records. A token for some models, a person outside the tenant and a viewing are refused what REST refuses.
A project of 400 models starts as fast as before. A nested read of 50 records with 10 related ones each
costs no more than twice the two lists.

## M82 · Know who acted, and see it at once

Two reviews on 29 December 2026 went over Atom and Studio, and over what changed since rc.4. Nothing they
found is against another release candidate. They found places where a page shows or does something as
another person than it says, and two where Studio is slower or larger than it has to be. The first three
steps were defects that a stable release waited for, and are done.

1. **An open page never becomes the superadmin's.** Done. When a [viewing](#m81--view-as-a-user-in-production)
   ended, the browser dropped its cookie, and the next button of a page that was still open wrote as the
   superadmin. The browser now keeps the ended viewing and is refused until the superadmin goes on as
   themselves or signs in. That does not cover **Stop**, nor someone else signing in in another tab. So
   Atom names a cookie's person in `atom-caller`, a page sends it back, and is refused once it is somebody
   else. The console and the TypeScript client do that. A page with `fetch` of its own has to do it itself.
2. **A call without an answer can be finished.** Done. Studio keeps it with its key and what was asked while
   the tab is open, for that project and database, until it is answered, forgotten or the database is reset.
   It offers to call it again as it was. Its server tells "no answer" from a refusal.
3. **A result names its call.** Done. It is cleared when the caller, the record or an input changes, also
   for an answer that comes late, and says what it was for.
4. **Two people side by side.** Opening the app as Ben turns the tab that is open as Ana into Ben, since
   both are at `localhost` and share its cookie. Only the guide says so. Give each person an address of
   their own, such as `ana.localhost`. Chromium finds it, and only the run's own gateway refuses it today.
   Try Firefox and Safari first.
5. **The same person everywhere.** Run and the canvas share whom the app is viewed as. The form of an
   operation starts with the first caller, and Data has a choice of its own. Both start with the shared one.
   The form remembers a caller by their place in the list: have it hold the person and the tenant.
6. **A changed rule runs in about a second.** Done. With `examples/shop` on SQLite it took 2.9 s until the app
   ran with it, and takes 1.2 to 1.4 s: the container is started again as long as the image, its settings and its
   ports stay as they were, and Compose makes a new one otherwise. The first start still runs Atom twice, so that
   it makes its tables before the passwords go in. Once would need the passwords to go in while it runs, and
   SQLite's file is then written from the host and from the container at once, which Docker Desktop does not make safe.
7. **The window gives its memory back.** One that was open for two hours held 390 MB of its own at rest,
   where the server alone goes back to 120 MB. The cause is not known, and that build has been replaced, so
   measure the current one first. CI adds up shared pages several times and would not notice: count what each
   process has of its own.
8. **From a rule to what it changed.** Take one app through with two people: what each should see, what each
   sees, the same operation as each of them, and what was written. Then view it read-only as one of them. At
   every step the page says who acted, what ran and what changed. Fix where it does not, and add nothing
   else. It is also what to show someone first, so the guide and the playground follow the same path.
   Beside the live result stands what the change to the rule did to access, and which version of the app runs.

Signing in as a sample person in Studio, who may write, and viewing as a user in production, which only
reads, stay two things with two names.

**Exit tests.** A page of the app that is open when a viewing ends by time, by **Stop** and by the
superadmin's sign-out can write nothing. An operation commits and its answer is lost: leave the page, come
back, call it again, and the same key made one write. Run an operation, then change the caller and the
record: no success shows until it runs again, and none when the first answer comes late. Two people are open
in two tabs and stay themselves after a reload. A changed rule holds in the running app within 1.5 s on
SQLite, with its log going on. A window that did its work and rested for a minute is within a budget of its
own memory.

## M80 · Try the app as anyone

Testing an app means looking at it as different people. Studio can do that, but it is hard to find:
"Sign in as" sits below the services and the log in **App › Advanced › Run, logs and services**. The
canvas has **View as**, which takes a role and picks the person itself.

1. **Run is a tab again**, beside Model, Access, Data and App, with the app's state, its log and its services. The log keeps
   its last 10,000 lines, and Docker's own logs are bounded.
2. **View as, on that tab.** People come first, with their tenant and roles, the last used on top and a
   search when there are many. One click opens the app as that person, and the console is the second choice
   on the same row. The log stays in sight beside them.
3. **The same person on the canvas.** View as there takes a person as well as a role, and both places
   remember the same choice.
4. **Every screen on the canvas.** The canvas shows the screens of `ui/screens.toml` that name the chosen
   role. A page that exists only in the UI's code is missing, and so is a screen for another role, and
   nothing says so. Add the pages found in the code, and show the screens the person cannot open too, each
   saying why. All roles live at once is not possible: the screens share one browser sign-in.

The list of people, the sign-in links and the list of screens stay in `proton-engine`, so that a hosted
product can offer the same. This signs in with the sample password of a local run, and can write, as a test
has to. Seeing what a real user sees is [M81](#m81--view-as-a-user-in-production).

**Exit tests.** From any tab of Studio, two clicks open the running app as a chosen person, by mouse and by
keyboard. In an app with a page that `ui/screens.toml` does not list, and a screen for one role only, the
canvas shows both or says why not.

## M81 · View as a user in production

Support has to see what a user sees. Without a way to, people share passwords or give themselves roles. A
superadmin, who holds the platform role `atom-admin`, asks Atom for an access token that reads as one user,
and only reads.

1. **The token.** `POST /auth/view-as` takes the user and a reason, and answers a token for 15 minutes, which
   reads in every tenant the user is in. There is no refresh token, and the token can get no other token, key or session. It is
   a session of its own: it ends at once when it is revoked, when the admin signs out or loses the role,
   and when the user is disabled. It names both, the user as `sub` and the admin as `act`
   ([RFC 8693](https://www.rfc-editor.org/rfc/rfc8693#section-4.1)). Its audience is its own, so an app's
   server that checks Atom's tokens by itself refuses it until it says otherwise. The other tokens are
   checked first, and cost nothing more.
2. **It never writes, whatever the app's rules say.** An app names its own actions, so the name of an
   action is not proof that it only reads. One list names the reads of REST, the app API and GraphQL that take
   the token, and everything else refuses it: `/app/execute`, whose code may do anything, gRPC and MCP too.
   Beneath that, the request's database connections cannot write, so that a path somebody forgot fails as
   well. History is written outside them.
3. **Not everything a user may read.** Passwords, keys, tokens, sign-in codes and recovery links stay
   hidden. The user's rules decide the rest, unchanged.
4. **Only superadmins.** Atom itself checks for `atom-admin`, at the start and on every request. No other
   platform role, tenant role or grant allows it, and an app's rules cannot open it to anyone. It takes a
   person who is signed in: an access token, a service or an agent cannot ask, even one of a superadmin.
   Nobody is viewed as another superadmin. It is off until the deployment turns it on. It lets a
   superadmin read what the app's rules may deny them, and proofs do not cover that, so `atom release`
   says when it is on.
5. **History.** Start, end, reason and each request name both people. The user sees on their profile who
   viewed as them, when and why.
6. **In the console.** **View as** on a user's page, which only superadmins see, asks for the reason, and
   opens the console with a bar that says who is viewed, how long is left, and ends it. The app on the same
   domain reads as them too, without a bar: its pages are its own.

It shares "history names both" with [M77](#m77--delegated-agents), which acts with a person's approval and
may write. Build that part once.

**Exit tests.** On both databases, with a token for a user who may do everything in their tenant: every
write route of every API is refused, listed from the routes themselves so that a new one cannot be missed, and
a write put past those checks fails in the database. The token reads what the user reads and no more, no
credential, and no other tenant. It stops after expiry, revocation, the admin's sign-out and the loss of
their role. It cannot be made for a superadmin, nor by anyone else: a tenant's admin, a holder of another
platform role, a superadmin's access token, a service, or someone the app's rules allow everything.

## M78 · A fast and measured runtime

1. **Event delivery.** Claim a batch for a limited time, commit, release the connection, publish,
   then record the result only if the claim is still current. An empty poll takes no write lock.
   Keep at-least-once delivery and document any change in ordering.
2. **Rate limits.** Apply the same rate limit to equivalent operations over REST, GraphQL, MCP and
   gRPC where supported. REST `/app/*` currently has no rate limit.
3. **Baseline.** Keep a reproducible load tool in the repository. Start with a release build on both
   databases and a representative case for each shape. Record hardware, data sizes, concurrency,
   p50 and p95 latency, throughput, queries per request, plan compilation time and index cost.
   Check query counts and plans on small fixtures in CI.
4. **Concurrency.** Check whether concurrent requests still run one at a time. Compare one client
   with several and fix any unintended serialization.

**Exit tests.** On both databases, stall the broker and verify that an unrelated write completes
while publication is still waiting. Back off on failure. With a healthy broker, drain 100,000
events without sleeping between successful batches. Shutdown stays responsive under continuous load.
Check equivalent rate limits and publish the baseline and concurrency results.

Stop a worker just after claiming a batch and again after publishing but before recording success.
Another worker must recover expired claims and reuse the same event IDs. With two PostgreSQL
publishers, verify that a late result from the first cannot overwrite the second's claim.

## M73 · Transactional operations

`/app/write` already makes up to 100 authorized writes in one transaction.

All seven steps are built. An app declares its operations in `proton.toml` and supplies their code: scripts
that the standard image runs, or functions of a Rust program with Atom inside. Both register in one way.
[Your own code](../../docs/content/docs/guide/code.mdx) is the guide, `examples/shop` the example.
Studio shows an app's operations and their code, checks its types, and calls one on the running app.

Tried on 28 December 2026 with Magistrala, whose 24 models run on PostgreSQL, on a copy of it: an operation
took the place of a check that its rules could not make. It held for refused callers, for one key sent
20 times at once and for agents over MCP. What it taught:

- An operation that only reads that there is *no* record, as "nothing is linked to it", can pass while
  another request makes one: 48 of 150 such pairs, sent at once, both went through. Both have to hold
  one record: `hold`, step 7. `SERIALIZABLE` stays ruled out. It refused requests that have nothing to do
  with one another ([baseline](../development/runtime-baseline.md#code-of-an-apps-own)), and it protects
  only from others that are serializable too, which an ordinary write is not.
- Since rc.3, JSON is written as it is read. A client that still sends it as text is not refused: the
  text is stored as a string. This belongs in the notes of the next release.

1. **Prototype the transaction** (done). A function reads stored values, computes and writes on one
   transaction, with its events. Rust, scripts and `/app/write` were
   [compared](../development/runtime-baseline.md#code-of-an-apps-own): a script adds 0.3 ms to a call. Declared steps
   were not built: code says the same with less to learn.
2. **Retry keys** (done). Every write of the app API takes a `retry_key`, on REST, GraphQL and MCP. The
   key is the caller's own. The tenant and the operation are part of the fingerprint, so another
   request under the same key is refused. A caller who left the tenant, or whose token no longer
   allows such a write, does not get the old answer. Keys last a day.
3. **Relative changes** (done). `{"add": -1}` in an update adds to the number the record holds, held by
   the record's `@check`.
4. **Named operations** (done). Each is an action of the policies: a rule says who may call it, and
   `context.operation`, which only Atom sets, what it may do beyond its caller. The code never holds the
   database connection. Proofs, tests and `atom fuzz` know the new fact.
5. **Required delivery** (done). With `requires_events`, an operation refuses to run while events are off.
   Consumers recognize repeats by the event ID.
6. **Settings** (done). `[settings]` in `proton.toml` declares the environment variables an operation's
   code gets, in both runtimes. Atom checks them as it starts. Left out until an app needs them: a page
   in Studio, and secrets for scripts.
7. **Limits over several records** (done). `db.Human.hold(caller.id)`, then count: of two operations that
   hold one record, the second runs again after the first. It works among operations that hold it, and
   needs only the right to read the record. It adds no revision and no event.

**Exit tests.** Exercise the same operation interface across unrelated schemas. Run each case on
both databases.

| Property | Outcome |
| --- | --- |
| Last unit | Many callers race for a quantity of one. One succeeds, with everything that belongs to it |
| Limited authority | A caller may reserve one unit through the operation but cannot set the quantity directly or through `/app/write` |
| Bound approval | Approval names a revision. An edit made meanwhile invalidates it |
| Hand-off | A state change and the work it causes commit together. A retry adds nothing |
| Intervals | Two overlapping reservations cannot both succeed |
| Several records | A failure at any step leaves nothing behind |

Inject a failure after each write and during the event insert. Send the same key concurrently and
retry after a lost response. Exactly one change and one set of events commit. Test changed input
and revoked access separately. Compare ordinary writes with the M78 baseline.

## M74 · One query model

1. **Shared query semantics** (done for summaries). They use the list builder: the same filters,
   search, visibility and paths to the records. `atom fuzz` compares the groups of each list with
   its records. Plans are not cached: compiling one takes at most 0.16 ms.
2. **Field selection** (done). `fields` in a list and in `/app/get`. What is not asked for is not read,
   and its rule not checked.
3. **Several sort fields**, with index advice. Waits for an app that needs it.
4. **Related records**, a few per parent, read from one snapshot: step 1 of
   [M83](#m83--graphql-for-each-app). They come through a declared `@reverse` or a set, beside the record's own
   fields.
5. **Grouping and aggregates** (done, `/app/summary`: count, sum, average, least and most) over records the caller may read. A hidden field cannot be learned by
   filtering, grouping, sorting or counting.
6. **Bulk changes.** Start with bounded, atomic changes on top of M73. Report input errors per item
   only where doing so reveals nothing about inaccessible records.
7. **Sets in a list** (done, `sets` in `/app/list`, `/app/get` and `related`). The ids of the members come under
   the set's own read rule, as `/app/members` gives them: one statement for each set, however many records the
   page has, 100 ids of each set at most. `related` brings the members as records.
8. **What may be done with each record** (done, `actions` in `/app/list`). One statement answers for the whole
   page what a check of each record would. A screen with buttons in its rows asked once for each row before.
   In an app's GraphQL every record has `allowed(actions: …)`, a related one too: one statement for each model.

**Exit tests.** Compare rows, masks, order, cursors, totals and denials across REST, GraphQL and MCP
for the relevant shapes on both databases and against the evaluator. For a fixed query, the statement
count stays bounded as the page grows. A denied or conflicting bulk item rolls back the entire change
and its events. Check simple lists and single reads against their M78 budgets.

## M75 · Typed contract and clients

- One description of what each model holds and takes (`proton-core/src/api.rs`) makes the OpenAPI file,
  the types of operations and the clients in TypeScript and Go.
- `[clients]` in `proton.toml` says where a client goes. It is one file without dependencies, written
  again when the models change. With 200 models, writing both costs nothing that can be measured
  beside loading the project, and TypeScript checks the file in 1.5 s.
- A client in Rust waits for a need: Rust code of an app runs in Atom, as an operation.
- Tool inputs for agents wait for one too. GraphQL types per model come with [M83](#m83--graphql-for-each-app).
- Opened again and closed on 28 December 2026 after a review: which fields take a relative change, a
  revision, a sort or a filter is decided in `api.rs` alone, so the clients offer nothing that Atom
  refuses. A field of another model does not compile in Go, and a large number is no `number` in
  TypeScript. The types of scripts ask for a revision where Atom does.

**Exit test.** A small client discovers, queries, edits and handles a conflict without hand-written
wire types. A wrong field fails while developing. CI finds a client that is out of date.

## M79 · Release gate

`atom release --base <revision>` compares access, checks, tables, migrations and the API with a Git
revision, and runs every test and proof. One `proton-engine` report serves the command, CI, Studio and
MCP. It has no lenient mode. Wider access and weakened checks wait for `access.approved.toml`, which
covers one change against one baseline. What does not hold, nobody can approve.

- `atom prove --keep` and `atom diff --keep` write a counterexample as a test (done).
- It only reads: a client that is out of date is reported, not written (done).
- It runs the migrations of each database that has them, PostgreSQL's in Docker, and compares the tables
  with the model (done).
- It loads each operation as Atom does, asks for the migrations of the configured database, and names
  the operations whose code changed, and the settings that changed (done). A new default waits for a
  person where a rule trusts code that may use it.
- Left: replay a counterexample against a running Atom.
- Left: tell a check that is left out on purpose, such as SQL that only `atom fuzz` compares, from one
  that could not run.
- A `[[call]]` in `access.tests.toml` calls an operation, and says what comes of it: done, with the records
  afterwards, or a status with its words (done).
  - Atom runs them, not Proton: a second runtime could disagree with the real one. `atom-server test <file>`
    calls `App::execute` on a SQLite database that Proton filled, looks at the records in the transaction it
    gets back, and drops it. A Rust program with Atom inside tests its operations the same way.
  - They run at the `now` of the file, with the defaults of the settings.
  - Without Docker the calls are reported as not run, and `atom test` and `atom release` fail while some were
    not. The latter names the operations that no test calls.
  - Left: calls at once and repeated retry keys, so that a limit kept with `hold` can be tested. They need
    commits, and mean something only on PostgreSQL.
- `atom deploy` still runs no tests or proofs. The guide puts `atom release` before it.

**Exit tests on a clean CI worker**

- With all required checks passing, block wider access and show who gained what. Approving that
  change lets it through. A further expansion needs fresh review.
- Repeat the [booking email change](../../docs/content/docs/guide/exercise.mdx). The example tests
  pass but a required property fails. Approving the access expansion still leaves the release blocked.
- Block a missing baseline, an unreviewed removal of a required property, an unknown proof or a
  skipped required test.

## First app without an agent

A small SQLite example with one app model, sample records, two people with different permissions and
passing tests (done). `atom new` writes it, with a plain UI and an `AGENTS.md`, so that any coding agent
goes on from it without a plugin (done).

The README has someone install a coding agent before it shows this app, which needs none. Show it first, and the
agent after it. `examples/shop` is the second exercise: a write that is refused, and an operation that is
called twice and done once.

**Exit test.** Within five minutes, a developer new to Atom can start the example, see different
records as each person, try an allowed and a denied write, then change one rule and explain the
difference. Try it with someone unfamiliar with the project.

### Browser playground with WebAssembly

Open `examples/first-app` on the website, switch between the two people and see who can read a
draft. Edit the Cedar rule and see the SQL and the list of notes change together.

On 28 December 2026 a temporary wrapper ran the unchanged `proton-core` in Chrome, Node.js and
Wasmtime. It compiled `examples/shop`, generated SQLite table definitions and planned a reservation
list for SQLite and PostgreSQL. The probe ran no SQL.

1. Expose diagnostics and SQL plans through a small `proton-wasm` crate in a Web Worker. Reuse
   the same compiler in the playground and Studio.
2. Run the SQLite plans against disposable sample data with SQLite Wasm. Show PostgreSQL queries
   as previews. Keep authentication and enforcement for real data in Atom.

**Exit test.** With no local server or installation, change one rule and compare each person's
visible notes before and after. The rows must match native Atom on SQLite. A broken rule shows a
diagnostic and clears stale results. Reset restores the original example.

## M76 · Upgrade and recovery

- Rehearse upgrades on populated databases, SQLite rebuilds included (done by hand at 1M records, see
  the [baseline](../development/runtime-baseline.md)).
- Say before a migration runs what it will block and for about how long (done,
  `atom migrate --database`).
- Document one way to deploy per supported target, and a restore of database, files and keys together
  (done, in the deployment guide).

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

## Jobs and functions

Done on 1 January 2027, with [a plan of its own](JOBS-AND-FUNCTIONS.md). An app's own code ran in Atom only as an operation:
one transaction, no network, started by a caller. This adds work that starts later or on time, and work that calls other services.

| The work | Runs as | Part |
| --- | --- | --- |
| Reads and writes records | An operation, started by a job | [M87](JOBS-AND-FUNCTIONS.md#m87--jobs-that-run-operations) |
| Calls another service | A function, in TypeScript in Atom | [M88](JOBS-AND-FUNCTIONS.md#m88--functions-that-call-other-services) |
| Takes more than a minute, or needs packages or other programs | Your own server, which takes jobs from Atom | [M89](JOBS-AND-FUNCTIONS.md#m89--jobs-for-your-own-server) |

- **Jobs wait in Atom's database**, where they commit with the write that causes them, on SQLite too.
  [FluxMQ](JOBS-AND-FUNCTIONS.md#atom-and-fluxmq) carries events to many readers, devices and live screens.
- **Order:** calls in tests from [M79](#m79--release-gate), [typed results](JOBS-AND-FUNCTIONS.md#typed-results-and-aggregates), M87, M88, M89.
- **Generic.** Each part is proved on two unrelated apps, and nothing of them goes into Atom.

## Work that continues throughout

- **Correctness.** Run affected operations on both databases through REST, GraphQL and MCP, and gRPC
  where it applies. Compare with the evaluator. Name cases that are unsupported or did not run.
- **The same over every API.** The table of calls from [M84](#m84--ready-for-a-stable-release) grows with each
  operation and API: two agents, two tenants, limited tokens and both languages of an app's code.
- **Performance.** Set budgets per workload from M78 measurements and run-to-run variation. Compare
  results first, then p50, p95, throughput and database work on the same hardware. Investigate
  regressions outside the budget. Keep `ATOM_APP_LISTS=plain` as the reference for lists.
- **Scale.** Run larger comparisons separately at 100k, 1M and 3M records with 1 to 100 clients.
  Cover filters, search, sorting, joins, totals, cursor walks and scoped tokens. Capture PostgreSQL
  custom and generic plans with buffers and SQLite plans. Include index maintenance on writes.
- **Optimization.** Address the largest measured cost first and stop when the budget holds. Candidates
  include batching checks, event inserts and audit writes, fewer read round trips, statement cache
  sizing, contention handling and cursor pagination for Atom's own lists.
- **Simplicity.** A small app works from project files alone. Product rules stay in the app. Ordinary
  reads and writes do not pay for features they do not use.

## Small leftovers

- `m28_amqp_mtls_local_principal` runs only by hand: it needs a broker with certificates.
- A person who is a member of two tenants belongs to neither, so nobody in them can read that person's
  name, and an operation cannot read its own caller. An app keeps a copy of the name meanwhile. Seen in the
  library app that an agent built on 28 December 2026.
- Sessions that ended stay in the database for good, where old refresh tokens and history are removed. Who
  viewed a user is told from a record that goes with its session, so it needs a life of its own first.
- The first script of Studio's pages has 445 of the 450 KB it may have. The next thing added to it has to
  load when it is needed.

## Waiting for a decision

- **How long the jobs of one tenant may wait behind those of another.** They run in the order of their time, so
  behind 5,000 operations of one tenant others waited up to 9 s on PostgreSQL and 57 s on SQLite. Sharing by turns
  costs every look for the next job something. Decide the longest wait that is fine, with an app that has such tenants.
- **Limits on sharing.** Whether someone who may share a record can be limited in which grants they
  give out. Proposed: an optional `grant_access` action that sees the template. Open: must an app
  declare it, at least where owners share their own records?
- **Callers who are not signed in.** Whether an app may have them at all.
- **Proton without Atom.** Whether it still serves projects that do not run on Atom. If not, its own
  row-level security, `atom materialize` and the second runtime, which 31 places ask about, go, and four
  examples move to Atom. The part of `atom rls` for Atom stays.
- **Who may create a caller.** Parked on 27 December 2026, to be weighed with the rest. Making a person,
  device or service in a tenant asks for `update` on the tenant. Whoever adds devices can then also
  change or disable any caller in it. The record, its app fields, membership and first key are separate requests,
  so a failure between them leaves a caller half made. Proton accepts a `create` rule on these models
  and `atom diff` reports it, but Atom never asks it. Proposed: Atom asks that rule about the values
  given, and one request makes the record, its fields, links, membership and key, or nothing. Open:
  - Whether this is `/app/write` taking callers too, or a larger `createEntity`.
  - What an app without such a rule does after an upgrade: who holds `update` on the tenant could no
    longer create.
  - What a retry answers when the first request made a token that cannot be shown again. The retry keys of
    M73 may settle it.

## Candidates

In order. Show the need and compare with the simplest alternative before promoting a candidate.

1. **Webhooks to addresses that customers give.** Signed, with retry, replay and duplicate suppression. Check at
   delivery what the receiver may see. [M88](JOBS-AND-FUNCTIONS.md#m88--functions-that-call-other-services) is for services that the app
   itself names, and does not cover these.
2. **Sign-in.** MFA, passkeys and recovery. Enterprise federation is separate.
3. **Files and search.** Resumable transfer, full text and vectors under field and row rules.
4. **Packaging.** Optional builds without PKI, files, broker auth or callouts. Deployment profiles. A
   verified move between databases. A release builds for Linux on ARM64 and for macOS already.

### Transactional lifecycle checks

Investigate after the jobs and functions work. An app that limits how many tenants a person may own can only ask a
callout today, and a callout is asked before the transaction. Two requests at once can then both pass. A job
after commit is too late to enforce the limit.

First try existing constraints. If they fall short, test a narrow, database-only check inside Atom's
tenant creation transaction. Serialize on the owner or allocation record and check authoritative usage
and entitlement, including records hidden from the caller. Expose only the decision. Keep creation,
membership, audit and events in Atom. Keep plan limits and ownership rules in the app.

Race two requests for the last slot on separate PostgreSQL processes and on two connections in one
SQLite process. Exactly one succeeds. Check restore, transfer and deletion wherever they affect usage.
Repeat for a membership or device limit in a second app before proposing a shared interface. Leave a
general lifecycle hook system out of scope.

### Is Atom worth its cost?

Atom asks a team to learn Cedar, its tenants and callers, and its migrations, and leaving it later means doing its
rules, operations and clients again. It earns that where people see different records and fields, and the
rules change often: a booking platform or a shared workspace, a shop or lending service, a fleet of
devices. The first two show it without a broker or certificates, so ask for users there first. An app with a few simple
roles, live collaboration or many ways for customers to sign in is better off elsewhere today.

These are judgments. To test them, build the same app on Atom and on Supabase with PostgreSQL, each the way its users
would, with the same data and expected answers:

1. Show 50 sorted records and their exact number, with shared records, a hidden field and someone who left.
2. Two buyers want the last item, and the winner's answer is lost. They ask again.
3. Review a changed rule that no test covers. Measure the time to find what it does, and to keep a test.
4. Restore a filled database with a replaced file and a waiting event.

A wrong answer loses. When both are right, compare the time to build, review and run it, and publish all of it.
The [earlier comparison](research/atom-vs-supabase-v2.md) is from before operations, clients and typed GraphQL.

## Left until something needs it

- Hosting for customers, a workflow engine, who is online now, and clients in more languages. Each needs people to
  run and support it.
- Live updates, [through FluxMQ](JOBS-AND-FUNCTIONS.md#atom-and-fluxmq) and not from Atom. A notice with ids only, which prompts an
  authorized read: with records in it, every receiver's rules would have to be asked for each change. Atom would need a
  topic for each record, where all events go to one address today. Compare with polling, and test revocation,
  deletion and reconnect.
- Arbitrary job payloads, configurable tenant quotas and a second queue provider. Revisit only with
  evidence from unrelated apps and the [workload measurements](JOBS-AND-FUNCTIONS.md#performance).
  npm packages, a second runtime and arbitrary HTTP routes are outside M88.
- Queries that an app writes itself. Try [typed results and aggregates](JOBS-AND-FUNCTIONS.md#typed-results-and-aggregates)
  and M74's existing projections first.
- Splitting large files such as `identity/service.rs` for its own sake. Take a part out when what it does changes.
- A second guard in PostgreSQL by row-level security. Decided against on 24 December 2026: a search for
  a rare word went from 2 ms to over 800 ms. The SQL is proved to be the rule instead.
- Update rules that compare the old value with the new one. `@once` covers the case at hand.
- Cedar's validation time grows with models × rules: 3.1 s for 400 models. Return to it above 200.
- A workflow language, more database engines, live schema swaps and stored access.
- What was measured on 29 December 2026 and is good enough: the statements a read takes (0.5 ms
  at the median on SQLite), Atom's memory (about 120 MB under load), the speed of Studio's pages (12 ms from
  tab to tab), and the size of the largest files. Studio and the console stay two programs.
- [What a hosted product cannot use yet](#what-a-hosted-product-cannot-use-yet).

## What a hosted product cannot use yet

A hosted product, multi-user and in the cloud, is to offer Studio's flow with pages
of its own. Found on 22 December 2026, and left until one needs it:

- **A model for questions.** `proton_harness::question::ask` takes none, and
  `fast` picks a small one for Claude Code alone. A turn takes one
  (`atom agent run --model`).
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

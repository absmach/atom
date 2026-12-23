# Hardening plan: Atom, Proton and Studio

> Historical document, finished. See the [current roadmap](../MASTER-PLAN.md) for priorities and what is left.

What to fix, speed up and harden, in one list and one order. It comes from the
review of Atom, Proton and Studio of 23 December 2026, at 91684f7d, and takes in
what the earlier review of Studio and the shared packages left open.

**Status:** done on 23 December 2026, on `v2` from 6967294f to a784907a (47 commits),
except what the log says was dropped or left.

Three promises decide what counts as a finding:

- **Atom** is the backend, and the value. It gives one answer about access
  everywhere, and does not lose what it accepted.
- **Studio** makes it easy to build on Atom. The first hour works without a
  detour, and nothing happens behind the person's back.
- **Proton** makes the work of agents verifiable. A check that passes means
  something, and an agent's change goes through it.

New features stay in [MASTER-PLAN.md](../MASTER-PLAN.md), with one exception: its
first milestone, M72, is phase 4 here, because two findings are the bugs it
removes.

## What holds up

- The 116 access cases of the two example apps get the same answer from Cedar,
  the evaluator, SQLite and PostgreSQL.
- Where rules are selective, Proton's SQL beats row-level security written the
  way Supabase advises: 8–11 ms against 22–98 ms on a million rows, and it
  hides fields as well.
- Of the 30 findings of the earlier Studio review, 28 are fixed (e65880b to
  21b4de2), and none has come back at 91684f7d. One is H26 below, and one is left
  as it is on purpose: `@atom/records` stays Atom-shaped until a second app needs
  it.
- `proton agent run` checks a turn before and after, holds one that widened
  access until a person agrees, and can undo it.
- The guide is short, concrete and mostly right. The commands tried from its SQL
  page run as written, and the filter it shows is what Proton prints.

The weak spots: rules that add numbers or nest deeply, two proofs that promise
more than they check, writes that race, agents in Studio, which skip the checks
that the command line makes, and docs that skip how a rule becomes SQL.

## Findings

**Checked** says how: *ran* means the case was run, *read* means the code does
what the finding says, *log* means the number comes from an earlier log.

**Weight**: **P0** loses work, allows what the rules refuse, or skips a
safeguard; **P1** is a wrong result, an outage one user can cause, or a claim
that is not true; **P2** is slow, fragile or confusing; **P3** is cleanup.

`proton-*` crates are in `proton/crates`, `atom-*` crates in `crates`, and guide
pages in `docs/content/docs/guide`. A bare `sql.rs`, `verify.rs` or `smt.rs` is
in `proton-core/src`.

### Atom: who may do what

| # | Finding | Where | Checked | Weight |
|---|---|---|---|---|
| H1 | **A sum in a rule that leaves 64 bits has five outcomes.** Cedar reports an error and skips the policy. The evaluator wraps around. SQLite makes the sum a float, so a record that Cedar refuses is allowed and listed. PostgreSQL fails the statement: one member's one record made the list answer 500 for the whole tenant. The prover counts without limits, so no proof sees it. The example app adds fields in its create and update rules only; there, a service with the longest possible duration made a guest's booking answer 500. | `proton-core/src/eval.rs:542-550`, `sql.rs:1641-1654`, `smt.rs:649-660` | ran, both databases and HTTP | P0 |
| H2 | **SQL ignores grants on a parent more than four models up.** Cedar allows, the database refuses, and `check` and `prove` say nothing. | `proton-core/src/sql.rs:1699` | ran | P1 |
| H3 | **A grant to a team does not reach the teams inside it.** The same split: allowed by Cedar, refused by SQL and missing from lists. | `sql.rs:1754-1783` | ran, both databases | P1 |
| H4 | **A grant on a folder does not reach folders nested through a set** (`inside: Set<Folder>`). | `sql.rs:1688` | ran, SQLite | P1 |
| H5 | **Access through a deleted parent stays.** With `@soft_delete` on a project, the owner of a deleted project still reads its tasks. A shop wants that (a seller sees old orders of a withdrawn product), a workspace may not. A rule can ask, once `deletedAt` is declared as a field, but the guide does not say so. | `sql.rs:1876`, `models.mdx:157` | ran | P2 |
| H6 | **Exported Cedar leaves out the tenant guard.** `proton cedar` writes `permit (principal, action, resource is Booking);` as it stands. In Atom the guard comes first; anywhere else this policy opens every tenant. | `proton-core/src/cedar.rs:18-19` | ran | P2 |
| H7 | **`proton rls` does not fit an Atom app.** Its functions take `bigint` ids where Atom has UUIDs, and platform roles stay as unfilled placeholders. On the example's tables, 1 of 20 got a policy. So the rules hold only for what goes through Atom: a reporting tool with its own database login reads every row it is granted. | `proton-core/src/rls.rs` | ran | P2 |
| H36 | **Stored access misses tables that a rule reads only inside a sum.** A model with `@materialize` keeps who may read what, and refreshes it when a table that the rule reads changes. The list of these tables skips sums, so the stored answer can be out of date. No shipped app uses it. | `materialize.rs`, `watched` | read | P2 |

H2, H3 and H4 fail closed: people miss access they should have.

### Atom: writes

| # | Finding | Where | Checked | Weight |
|---|---|---|---|---|
| H8 | **Two guests can book the same slot.** Same slot, same moment: 201 and 201. The guide warns of it, but the example's schema says that a booking endpoint checks it under a lock, and the repository has no such endpoint. | `writes.mdx:99-101`, `examples/proton-app/schema/app.cedarschema:98-99` | ran over HTTP | P0 |
| H9 | **The second of two editors wins, silently.** Both get 200 and the first edit is gone. A client cannot say which version it edited: `expected_revision` is an unknown field. | `atom-api/src/app.rs:418`, `atom-app/src/writes/plans.rs:171-211` | ran over HTTP | P0 |
| H10 | **A rule cannot say "once".** An update rule must hold for the record before and after, so "cancel while not cancelled" refuses every cancellation. The example therefore keeps cancellations in a second table, where a constraint against overlaps cannot see them. | `examples/proton-app/README.md:27` | read | P2 |
| H37 | **On SQLite a new reference on an existing model gets no foreign key.** The migration leaves a comment, and a person has to rebuild the table by hand. PostgreSQL gets the key. New conditions on a row (4.2) would end the same way. | `proton-core/src/migrate.rs`, `diff` | ran | P2 |

### Proton: what a passing check means

| # | Finding | Where | Checked | Weight |
|---|---|---|---|---|
| H11 | **`tenant_isolation` cannot fail.** It asks whether an allowed request can miss the guard, and the guard is part of "allowed". A policy that permits everything still gives 14 of 14 proved. Isolation itself holds, because the guard is always added. The guide says this proof finds "a rule that forgets where the record lives". | `proton-core/src/verify.rs:266-285`, `smt.rs:919`, `checks.mdx:29` | ran | P1 |
| H12 | **`no_self_grant` misses access gained by moving a record.** It looks only at fields that hold people. Four shipped apps allow 28 such gains: Magistrala 21, `projects` 3, `projects-fixed` 3, `device-fleets` 1. In `projects-fixed`, which ships as the app that proves everything, an editor can make a project of their own and move a task into it. In Magistrala, someone who manages a channel but may not publish on it can move it into a group where they may. | `verify.rs:343-385`, `smt.rs:1388` | ran | P1 |
| H13 | **Two built-in properties have no test in which they fail**: `tenant_isolation` and `no_dead_rules`. H11 went unseen for that reason. | `proton-z3/tests/verify.rs` | read | P2 |
| H14 | **Fuzzing covers less than its counts suggest.** It never draws numbers near the limits of 64 bits, nor a grant to a team. In seven worlds of the example, 290 of 110,703 rewritten lists found anything, and in four worlds none did. One world takes 20 s on one thread, and CI has no fuzz job. | `proton-engine/src/fuzz.rs:18, 87, 423` | ran | P2 |
| H15 | **`matrix` leaves out an app's own actions** (`publish`, `manage_access`) and shows `member` twice. | `verify.rs:568-622` | ran | P2 |
| H16 | **An agent in Studio's terminal is not checked.** Comparing access, holding a turn that widened it, and undo exist only in `proton agent run`. Studio's server has no route for them since the conversation pane went. The skill asks the agent to compare and report by itself. | `proton-engine/src/agent.rs:47-60, 200`, `proton-server/src/api.rs:57-120` | read | P0 |

### Studio and the first hour

| # | Finding | Where | Checked | Weight |
|---|---|---|---|---|
| H17 | **Links in Atom's e-mails lead nowhere.** Password reset, e-mail change, invitation and sign-in with a provider point to pages that neither Atom nor its console has. The console has no "forgot password". The defaults in the code also lack the console's `/console`. | `atom-core/src/config.rs:1106, 1201-1210`, `ui/routes.tsx` | read | P1 |
| H18 | **Opening the UI tab calls the person's coding agent without a click.** Once per project it sends the app's description and screens, on that person's account. | `proton/apps/studio/src/ui/look.tsx:50, 268-281` | ran | P1 |
| H19 | **A scoped token can never do an app's own action.** The token check, the API and a database constraint know read, create, update and delete only. Delegated agents (M77) need more. | `proton-core/src/contract.rs:108`, `atom-domain/src/identity/access_tokens.rs:201-212`, `migrations/014_access_token_scopes.sql:11` | ran | P2 |
| H20 | **No CI job installs Atom and signs in.** MASTER-PLAN asks for one, and for the Compose demo's bootstrap to be reconciled with v2 first. Compose also pulls `atom:latest`, which only `main` publishes and which is older than Proton apps. | `.github/workflows`, `docker-compose.yml:43` | read | P1 |
| H21 | **`proton … \| head` panics** with "failed printing to stdout". | `proton-cli` | ran | P3 |

### Speed

| # | Finding | Where | Checked | Weight |
|---|---|---|---|---|
| H22 | **A sorted list reads and sorts every row.** The order starts with `… IS NULL`, which no index serves: 313 ms for the first page of a million bookings, and 2.3 ms with a plain order. | `proton-core/src/list.rs:788-792` | ran, PostgreSQL 18.7 | P2 |
| H23 | **Index advice knows nothing about sorting.** | `proton-core/src/advise.rs:81` | read | P2 |
| H24 | **Hidden fields repeat the same grant lookups.** Five hidden fields make 15 lookups where 3 would do, 21 KB of SQL and about 2.3 ms of planning. | `sql.rs:1009` | ran | P3 |
| H25 | **`diff` asks its questions one after another.** Each agent turn waits for it once phase 3 is in. | `verify.rs:628-752` | read | P3 |

### Documentation

| # | Finding | Where | Checked | Weight |
|---|---|---|---|---|
| H31 | **No page says that Cedar's engine decides nothing while Atom runs.** Cedar checks the rules when Atom starts. After that Proton writes SQL from them for each request, and the database answers. Cedar's own answer is used only to judge tests and proofs. Someone who knows Cedar will expect the opposite, and the docs leave it open. | `access-control/index.mdx:12-15`, `architecture/proton.mdx:216-219` | read | P2 |
| H32 | **The way from a rule to SQL skips its middle.** `database.mdx` follows one rule to its SQL, and does it well. It does not say how several permits and a forbid combine, or what a set, a grant or an optional field becomes. The tree between rule and SQL is named only on the architecture page. No page lists what does not compile: `containsAny`, `containsAll`, `isEmpty`, `*`, and `like` on a record's field. They all stop with P0212, which the guide explains as "the model has no such action". | `database.mdx:10-50`, `diagnostics.mdx:26` | ran | P2 |
| H33 | **Nine statements are wrong or leave out what matters.** They are listed in step 8.1. | see 8.1 | ran, read | P1 |
| H34 | **The guide has no diagram**, only 30 pictures of Studio. The site has 12 diagrams, all in Mermaid and none of them in the guide. Studio cannot draw Mermaid, and no guide page links to the architecture pages. The best explanation, `architecture/proton.mdx`, is 665 lines and opens with Cargo workspaces. | `docs/content/docs` | read | P2 |
| H35 | **Nothing keeps printed output current.** SQL and counts such as "174 checks" are typed by hand. Magistrala's README drifted that way, and phases 1 and 2 change these numbers. | `checks.mdx:15`, `exercise.mdx:23-24` | read | P2 |

### Left open by the earlier review

| # | Finding | Checked | Weight |
|---|---|---|---|
| H26 | **The conformance suite is in no workflow.** `proton/conformance/explorer.mjs` compares Atom's explorer with Studio's on one database. | read | P2 |
| H27 | **`cancelled_requests` failed once on SQLite.** The cause is unknown. | log | P2 |
| H28 | **The live AMQP suites never run in CI.** `m27_live_amqp_delivery` and `m28_amqp_mtls_local_principal` are skipped by name, since there is no broker. | read | P2 |
| H29 | **The console cannot make a grant or add someone to a set field.** The API can. Ending a grant works. | read | P2 |
| H30 | **One web test failed once** while a release build ran, and passed in five other full runs. | log | P3 |

Two matters of taste wait for you: the one-row layout of a 200-model chain, and the
thin edge at 20 % zoom.

## How to work a step

The hard decisions are made, and the hardest code is written and tested outside the
repository. A session at a lower effort builds one step and does not decide again.
Each step names its effort, its commits and the test that fails first. A step with a
patch or a sketch has been built and run. The others are designs read against the
code, so a detail may turn out differently: follow the aim and note it in the log.

Start each session with this, and nothing else:

> Read "How to work a step" and step 1.1 in
> `product-docs/roadmap/HARDENING-PLAN.md`, and the findings it names. Do that step
> only, then stop.

1. **One step, one session**, at the effort the step names. In the order of the table
   of phases.
2. **Look first.** `git status` and `git log -5`. If someone else has changes in the
   files of the step, stop and say so. Find each place by the name given here, not by
   line number: numbers in the findings are those of 91684f7d.
3. **See it fail.** Write the test the step names and run it before the fix. If it does
   not fail as described, stop: the finding may be gone. Where there is a patch, take
   its tests first and the rest after.
4. **Use the patch** where the step names one (below). Read every hunk before keeping
   it, then do what stands under *Still to do*.
5. **Finish in the same step:** callers, examples, contract files and the page of the
   guide. No compatibility layers. Judge the change against a shop, a workspace, a
   device fleet and a small service: Atom and Proton stay generic.
6. **Check** with the commands below, all of them that fit what changed, on both
   databases. A changed query keeps its rows, fields, order, cursors and totals.
7. **Write a line in the log** at the end of this file: what was done, what was run, and
   what turned out differently.
8. **Ask before each commit**, with the message and a summary. Titles are plain and
   short, without `fix:` or names of tools. Under 300 changed lines without tests, so
   the step says where to split. Never push without a separate yes.

**Stop and ask** when a test that is not in the step has to change its meaning, when
SQL lets through what Cedar refuses, when a proof answers "unknown", when a change needs
a decision that is not in this file, or when the same problem survives two attempts.
Do not weaken a test, a rule or a proof to get on. Canvas work goes on beside this:
in `proton/apps/studio/src/ui` this plan touches only `look.tsx`.

**Patches** are in `~/.cache/atom-hardening`, made at 17099e4d, and build on one another
in this order. Together they passed formatting, clippy, all of Proton's suites, the new
fuzzing on SQLite and PostgreSQL, and the access tests and proofs of every shipped app.
Atom's integration modules ran with them too: 367 tests pass on each database. Not run,
for lack of a broker, an EST client or a PKCS#11 token: `m27_live_amqp_delivery`,
`m28_amqp_mtls_local_principal`, `m41_pki_est` and `m42_pki_pkcs11`.

| Patch | Step | Lines without tests |
|---|---|---|
| `1-sums.patch` | 1.1 | 200 |
| `2-parents.patch` | 1.2 | 440, with the small apps that the fuzzer tests |
| `3-moves.patch` | 2.2 | 360 |
| `4-sort.patch` | 6.1, required fields | 20 |
| `cancel-sketch.patch` | 4.5, rules and access cases only; applies on its own | 65 |

Apply with `git apply <patch>`. If one no longer fits, try `--3way`, and else build it by
hand from the step, with the patch open beside it.

**Commands**

| What | Command |
|---|---|
| Proton | in `proton/`: `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace` |
| Proton on PostgreSQL | in `proton/`: `cargo test --locked -p proton-engine -- --ignored --skip bench_`. It uses Docker, or the empty throwaway database in `PROTON_TEST_PG`. Never name one that holds data |
| Every shipped app | `proton test <app> --sql` and `proton prove <app>`, with the program just built, `proton/target/debug/proton` |
| Atom | `cargo test --locked`. A module that needs a database: `cargo test --test it <module>:: -- --include-ignored --test-threads=1`, once with `DATABASE_URL` naming an empty PostgreSQL database and once with `ATOM_TEST_BACKEND=sqlite ATOM_TEST_SQLITE_PATH=<new file>`. Each module wants a database of its own, so modules can run side by side |
| Pages | `pnpm lint`, `pnpm typecheck`, `pnpm test` |

The suites of `proton-core`, `proton-z3` and `proton-engine` take 1:45 to build from
nothing and about a minute to run. The fuzzing on PostgreSQL takes 45 seconds. Atom's
modules take four minutes with seven at a time. `m25_cache_invalidation` needs a Redis,
named in `ATOM_TEST_REDIS_URL`, and fails without one.

**Checks each app should show.** Phase 2 changes them; after 2.1 and 2.4, write the new
numbers here.

| App | At 17099e4d | After 2.2 |
|---|---|---|
| `crates/atom-app/project` | 72 | 72 |
| `examples/magistrala` | 117, 3 skipped | 144, 3 skipped |
| `examples/proton-app` | 174 | 188 |
| `proton/examples/device-fleets` | 20 | 22 |
| `proton/examples/fleet` | 31, 2 refuted on purpose | the same |
| `proton/examples/grants` | 6 | 10 |
| `proton/examples/projects` | 35, 7 refuted on purpose | 38, 10 refuted on purpose |
| `proton/examples/projects-fixed` | 38 | 42 |

## The plan

| Phase | True when it is done | Findings | Needs | Effort |
|---|---|---|---|---|
| 1 | Cedar, the evaluator, both databases and the prover answer alike, and a fuzz job watches it | H1–H6, H14 | | medium |
| 2 | Every proof can fail, and has a bad app that makes it fail | H11–H13, H15, H25, H36 | 1 | medium |
| 3 | An agent's change to the rules waits for a person in Studio too | H16, H18 | 2 | high |
| 4 | Of two editors or two guests exactly one succeeds, and the other is told | H8–H10, H37 | | high |
| 5 | Install, sign in, invite, reset a password and give access, without a detour | H17, H19–H21, H29 | | medium |
| 6 | Sorted lists use an index | H22–H24 | 1 | medium |
| 7 | The rules hold for other database logins too, in apps that ask for it | H7 | 1 | high |
| 8 | A reader learns from the docs how Atom works and how a Cedar rule becomes SQL | H31–H35 | 1, 2 | medium |
| 9 | Nothing is left of the earlier review but decisions | H26–H28, H30 | | high |

Phase 1 comes first because it holds the only case where a database allows what the
rules refuse. Phases 4 and 5 touch other code and can run beside 2 and 3. Step 8.1 only
corrects pages and can go at any time. The rest of phase 8 waits for 1 and 2, which
change the SQL and the counts that it shows. Effort is that of the hardest step.

### Phase 1 · The same answer everywhere

**1.1 Sums that leave 64 bits** (H1) · medium · one commit · `1-sums.patch`

- *How it works.* Each policy that adds or subtracts a field gets one more condition,
  `Pred::Fits`: all its sums stay within 64 bits. A permit holds only if they do. A
  forbid holds also if they do not. This is added in `cedar.rs` where policies of one
  action are joined, so a `!` in a rule cannot turn it around, which the first prototype
  got wrong.
- *And at the door.* Each field in a sum gets a limit, the largest number divided by the
  parts of the sum. `write.rs` refuses a value beyond it with a 400. The prover may
  assume the limits, so its numbers without end stay honest. A number in a rule beyond
  the limit is the new diagnostic P0216.
- Cedar may still allow where the sum that fails is never reached. Atom then refuses:
  narrower than Cedar, never wider.
- *Fails first:* `a_sum_past_64_bits_never_gives_access` in `proton-engine/src/fuzz.rs`,
  which is in the patch. On SQLite rows get through that Cedar refuses; on PostgreSQL the
  statement fails.
- *Check:* it prints `324 decisions, 113 allowed, 51 only by Cedar`, the same on both
  databases.
- *Still to do:* a row for P0216 in `diagnostics.mdx`, a sentence about sums in
  `policies.mdx`, and an HTTP test beside `m70_app_updates`: a service with the longest
  duration is refused with 400, and a row with it that was written by SQL leaves the list
  at 200.
- *Traps:* cast only the side that reads the record. `:now::numeric` changes the
  parameter's type. Limits stay out of `schema.json` on purpose: otherwise every edit of a
  rule would ask for a migration.

**1.2 Parents, teams and sets, however deep** (H2, H3, H4, H14) · medium · two commits ·
`2-parents.patch`

- *Commit 1, the SQL* (`sql.rs`, `schema.rs`). `edges` lists the fields by which records are
  in others, references and sets alike. `nested` follows records inside records of the same
  model with one recursion, down for what a grant covers and up for the caller's groups.
  Between models each step is written out, with no limit of four. For that to end, models may
  not be in each other: the new P0183 refuses a ring.
- *Commit 2, the fuzzer* (`fuzz.rs`, `verify.rs`, `main.rs`), with small apps of its own.
  Worlds run side by side. Grants go to groups too, twelve a world. Numbers reach the limits
  of 1.1. Lists are compared only in some of the worlds, because that takes nearly all the
  time.
- *Fails first:* `random_worlds_of_small_apps_decide_alike_in_sql`. With only the fuzzer
  and step 1.1 it finds 1 difference in `chain`, 2 in `teams`, 6 in `units` and 14 in
  `folders`. With the SQL it finds none, on both databases. So apply the fuzzer first and
  see it fail, but commit the SQL first: each commit is then green.
- *Speed, measured* on 300,000 devices in 3,906 groups six deep, PostgreSQL: the same rows
  and counts, and the same times (first page 16.7 ms before, 16.4 ms after). The SQL of
  apps without nesting, teams or sums does not change by a byte.
- *Still to do:* a row for P0183 in `diagnostics.mdx`, one sentence in `policies.mdx` that a
  grant reaches everything inside, however deep, and a run of `m60_app_grants`.
- *Traps:* PostgreSQL allows one recursive part per query. P0118 already refuses two parent
  fields of the same type, so there is only one. The way for nested records comes last,
  since it finds the most.

**1.3 A fuzz job** (H14) · low · one commit

- Give `proton fuzz` an option `--lists <n>`, in how many worlds lists are compared, with 1
  as the default. `main.rs` passes `worlds` twice today.
- Print how many rewritten lists found something, and fail when an app has grants and none
  did: a comparison of empty lists proves nothing.
- In `rust.yml`, job `proton`, after the tests that need Docker: every shipped app with
  `--worlds 20 --seed $GITHUB_RUN_NUMBER`, on SQLite and with `--pg`. A failure prints its
  seed, which repeats it.
- *Check:* the step stays under two minutes. If not, fewer worlds for the largest app.

**1.4 Say what a deleted parent means** (H5) · low · one commit

- Decided: access through a deleted parent stays. No change to the compiler.
- `models.mdx`, at soft delete: say so, and show how a rule asks for more, with
  `deletedAt` declared as a field: `!(resource.project has deletedAt)`.
- No shipped app uses `@soft_delete`, so a small app in the tests of
  `proton-engine/src/sandbox.rs` holds both: access stays without the condition and ends
  with it, in the evaluator and in SQL.

**1.5 Exported Cedar that is safe elsewhere** (H6) · medium · one commit · not tried yet

- `proton cedar` writes one more policy, first in the file:
  `forbid (principal, action, resource) unless { context has admitted && context.admitted };`
  and `admitted?: Bool` in each action's context. A comment says who sets it: whoever asks
  Cedar first checks that the record is in the request's tenant and the caller is a member
  or holds a platform role. Without that, everything is refused.
- Why not a rule per model: membership without a role does not exist among the exported
  entities, and Atom checks it before Cedar (`decide_one` in `cedar.rs`).
- Only the export changes: a function beside `schema_text`, called from `Cmd::Cedar`. The
  text that `Engine` uses stays, since it checks the guard itself.
- *Fails first:* a test that gives Cedar the exported text alone and asks for a record of
  another tenant. It is allowed today.
- *Done when:* with `admitted` from the guard, Cedar decides the cases of `proton-app` as
  Atom does, and without it refuses them all.

### Phase 2 · Proofs that can fail

**2.1 Replace `tenant_isolation`** (H11) · medium · two commits

- *Commit 1.* Remove it from `verify.rs`, `checks.mdx`, `proton/README.md` and the
  `proton-cedar` skill. Isolation is tested where it is made: one test in
  `proton-engine/src/sandbox.rs` takes every shipped app, a caller of one tenant and
  records of another, and runs every plan that Atom sends: list and count, check,
  `allowed_plan`, create, update and its result, delete, `member_plan`, survey and
  explorer. None returns or changes a row. Remove the guard in `sql.rs` by hand once, to
  see the test fail.
- *Commit 2.* A question that can fail: `builtin.open_to_members.<Model>.<action>`, for
  update, delete and the app's own actions. *May a plain member, without a role or a grant,
  do this to every record?* The goal is `exact_roles` with no role and membership, the
  guard, no grants, and not allowed. If nothing satisfies it, the check is refuted.
  `@skip_open_to_members("reason")` works through the skips that exist.
- *Check:* it finds nothing in the shipped apps. For update and delete this is known: no
  row without a role says `always` in today's `matrix`. If an app's own action is open,
  stop and report.
- Not tried yet. `no_dead_rules` is the pattern: it too is refuted when nothing satisfies
  the question (`holds_if_unsat: false`), so there is no example to show.

**2.2 Moving a record gives nothing new** (H12, H36) · medium · three commits ·
`3-moves.patch`

- *The question.* For each reference that decides access, by a rule that reads through it
  or by a grant on what it names: can someone who may write it move the record to where
  they gain an action they did not have? Asked of reading, changing and deleting, of the
  app's own actions such as `publish`, and of what is inside the record, such as a rule's
  alarms.
- *Who is trusted.* Whoever holds a role that the rule on that field itself asks for. This
  is decision 2, and it needs no skip: `update.group` with `group_operator` proves, and
  widening that rule later to people without a role is refuted again.
- *Commit 1* (`smt.rs`, `policy.rs`, `cedar.rs`, `materialize.rs`): a changed field at the
  end of a path, questions without roles, and `Pred::paths`. *Commit 2* (`verify.rs`,
  `sandbox.rs`, tests): `no_gain_by_moving`, and examples replayed on the record they are
  about. *Commit 3:* the apps, Atom's test and the docs. `Pred::paths` also mends H36, which has no
  test yet: a `@materialize` model whose rule adds a field of another record.
- *Fails first:* `moving_a_record_cannot_grant_what_comes_with_the_place`. Without the
  repairs of commit 3, Magistrala has 21 refuted checks, `projects-fixed` 3 and
  `device-fleets` 1. The evaluator, Cedar and SQL confirm Magistrala's 21.
- *The apps.* `projects-fixed` and `device-fleets` get a rule on the field that moves.
  Magistrala gets `group_operator`, included in `operator`: it creates, changes and deletes
  groups, and alone sets `update.group` on devices, channels and rules and `update.parent`
  on groups. The PostgreSQL migration follows `0007_engine_role`; SQLite needs none.
- *Atom's test* `a_move_needs_its_rule_where_it_ends` keeps its meaning and changes a rule.
  It adds a permit of its own for `update.group`, and permits add up, so next to Magistrala's
  new one it no longer closes anything. In the patch it is a `forbid`.
- *Still to do:* three access tests in Magistrala (a manager alone and a group operator alone
  are refused, both together are allowed), its README, the text on this check in
  `checks.mdx` with the repair, and the counts in `checks.mdx` and `exercise.mdx`.
- *Not now:* a group operator for one group only. As a grant template it has a hole: given on
  a single channel, it lets the holder move that channel into any group.

**2.3 A bad app for every built-in property** (H13) · low · one commit

- One table in `proton-z3/tests/verify.rs`: property, an app that breaks it, an app that
  keeps it. A test reads the names of the properties from the findings of all shipped apps
  and fails when one has no row.

**2.4 Show everything in `matrix`** (H15) · medium · one commit

- `Verifier::matrix` also asks for `m.actions`, as `Target::Custom`.
- A project with a role named `member` has two rows of that name. Call the row without a
  role `no role` in what people see. Inside, `screens::rules::MEMBER`, `coverage.rs` and
  `see-tenant.tsx` look for `"member"`, so change them together, and `props` with
  `@as("member")` keeps its meaning.

**2.5 `diff` side by side** (H25) · low · one commit

- `Verifier::diff` collects its queries first and gives them to `run_all` with the old
  schema, as `builtins` does. Order and texts stay. *Check:* `diff_reports_exactly_the_changes`.

**2.6 Say what is true** · low · one commit

- `checks.mdx`, `architecture/proton.mdx` and `proton/README.md` on what a proof covers, the
  `proton-cedar` skill, and the header of `proton-core/tests/cedar_agrees.rs`, which says that
  Cedar decides while Atom runs. SQL decides, and Cedar is what it is tested against.
  Magistrala's README has old counts: 46 cases and 110 checks, where there are 56 and 117
  (144 after 2.2). Search for `tenant_isolation`: nothing should be left.

*Phase 2 is done when* `proton prove` on every shipped app proves everything or shows a skip
with a reason, and breaking any built-in property makes a test fail.

### Phase 3 · Agents are checked in Studio

**3.1 One review for every way of working** (H16) · high · four commits

- *What is compared.* The project as it is, with the last state a person accepted. That
  state is a copy in `.proton/accepted/`, beside the turns and ignored by git like them:
  `proton.toml`, `schema/`, `access.props.cedar`, `access.tests.toml` and `seeds/`.
  `project::load` reads it like any project. It is written to a new folder and then
  renamed, so half a copy never counts.
- *When it is made.* The first time Studio opens a project that compiles while no agent is
  at work. Afterwards only a person moves it, by **Accept** or by `proton agent accept`.
  Narrower rules do not move it: from narrow back to accepted is nothing new.
- It guards against mistakes, not against an agent that means harm: agents run as the
  person and could change the copy.
- *Commit 1, engine* (`proton-engine/src/agent.rs`). `Checks::since(dir, accepted)`,
  `accepted(dir)` and `accept(dir)`. `held` becomes public. `proton agent run` keeps its own
  comparison with the state before the turn, and its `accept` moves the copy too. *Fails
  first:* a test that widens a rule, asks for the review, accepts it, and gets an empty one.
- *Commit 2, server.* `GET /review` gives what is held and since when. `POST /review/accept`
  accepts. The answer is kept with `Kept`, by the version of the project and a counter that
  accepting raises. `Facts` gets `held` and the first sentence of it, and `next()` shows it
  after failing tests and before "Checking the access rules". While an agent is at work
  nothing is held: `made::follow` already notices when the last one stops, and there tells
  `project`, so that pages ask again. *Fails first:* in `proton-server/tests/api.rs`, a
  rule widened on disk is not in `/next`.
- *Commit 3, page.* A view **Changes** in Access (`access.tsx`, `AccessView`): one line per
  gain with its example, **Accept**, and **Have the agent put it back**. The second is a new
  `Task::PutBack` in `proton-server/src/asked.rs`, with its words in
  `proton-engine/src/studio/asks.rs`. The line under the header leads there. Edits by hand
  are reviewed the same way.
- *Commit 4,* `proton deploy` refuses while something is held, lists it, and goes on with
  `--accept-wider` (decision 3). Without an accepted state, as in CI, it says so and goes on.
- *Done when:* a script that stands in for an agent, as in `proton-harness/tests/turn.rs`,
  widens a rule in Studio's terminal, the line under the header names the gain within a few
  seconds of its end, and accepting clears it in every open tab.

**3.2 Ask before sending** (H18) · low · one commit

- `look.tsx`: `useIdeas` calls the agent from an effect. It becomes a button, **Suggest
  ideas**, that names the agent and says what it gets: the description of the app and its
  screens. The offers that need no agent show at once, as now.
- *Fails first:* a test in `look.test.tsx` that renders the tab and expects no request to
  `/ui/ideas`.

### Phase 4 · Safe writes (M72)

An annotation in Cedar takes one string at most, so lists go into it with commas, as in
`@includes("a, b")`.

**4.1 Revisions** (H9) · high · three commits

- *In the schema:* `@revision version: Long` on a field, a third kind of `Stamp` beside
  `@created` and `@updated`. A new record gets 1. Every write adds 1 in the statement itself
  (`"version" = t."version" + 1`), also when only a set field changes (`member_plan`). A
  client that sends a value is refused, as for the other two. Not shown to someone who may
  not read the field.
- *In a request:* `expected_revision` in `UpdateRequest`, `DeleteRequest` and
  `MemberRequest`. GraphQL and MCP pass these on. It is required for models that keep a
  revision (decision 4) and refused for others, both with 400.
- *In the statement:* `update_plan`, `delete_plan` and `member_plan` add
  `AND t."version" = :expected`. No row back means refused or moved on, so a second plan asks,
  in the same transaction and with the same rules, for the current number. A row there means
  409 with that number; none means the answer of today. So only someone who may change the
  record learns that it moved on. `ListError` gets `Moved(i64)`. `AppError::Conflict` holds
  only a text, so the number needs a variant of its own, as `RateLimited` has.
- `retried` runs the whole again after a conflict in the database, and the second run finds
  the new number. Do not read the revision again before retrying.

| The caller | Answer |
|---|---|
| cannot read the record, or it is gone | as today, the same for both |
| can read it, may not change it | as today |
| may change it, and it moved on | 409 with the current revision |
| may change it, and nobody else did | 200 with the new revision |

- *Commits:* compiler and plans; runtime and the three interfaces; the console, which sends
  the revision and on a conflict shows both versions.
- *Fails first:* two updates of one record with the same `expected_revision` over HTTP, on
  both databases: one 200, one 409. Today the field is unknown.

**4.2 Conditions on a row** (H37) · medium · two commits

- *Commit 1, SQLite* (`diff` and `rebuild` in `migrate.rs`). A table is rebuilt only where a
  column accepts more than before. A new constraint is left as a comment for a person.
  Rebuild for these too, when each new column is optional or has a default, and copy the
  columns that both tables have. Keys are not checked during a rebuild, so a new
  `FOREIGN KEY` counts only on a new column, which is empty. A row that breaks a new
  `CHECK` stops the migration by itself.
- *Fails first:* a test that adds an optional reference to a model. Today the change for
  SQLite is commented out, and `proton test --sql` says D0108.
- *Commit 2, the annotation:* `@check("startsAt < endsAt")` on an entity. Two fields of the
  record, or a field and a number, with one comparison; several with `&&`. Nothing else, and
  a diagnostic for the rest. It becomes a `CHECK` through `cons` in `sql.rs`, named after the
  model. PostgreSQL adds it to an existing table already.
- `refused_value` in `atom-app/src/writes.rs` finds one field by the constraint's name. Teach
  it these, so the answer is 400 with the condition in words.
- *Trap:* a condition on an empty field holds, as always in SQL. `annotations.mdx` says so.

**4.3 Set once** (H10) · medium · one commit

- `@once` on an optional field: it can be filled, then never changed or emptied. In
  `update_plan`, a written field with it adds `AND t."column" IS NULL`. The second plan of
  4.1 tells refused from already set: 409, "is set once". The rule language stays as it is.

**4.4 No overlap** (H8) · high · two commits

- `@no_overlap("business, startsAt, endsAt unless cancelledAt")` on an entity: the fields
  that must be equal, then start and end, and an optional field that frees the slot when it
  is set.
- PostgreSQL: `EXCLUDE USING gist ("business_id" WITH =, int8range("starts_at", "ends_at")
  WITH &&) WHERE ("cancelled_at" IS NULL)`, with `CREATE EXTENSION IF NOT EXISTS btree_gist`.
  Slots that touch do not overlap. A range that ends before it starts is an error, so the
  compiler requires a `@check` that the start comes first.
- SQLite: a trigger before insert and before update that raises when such a row exists.
  Writers take turns there, so nothing slips between.
- The answer is 409, "this time is taken", never by whom.
- *Check first,* since both are from memory: that the owner of a database may create
  `btree_gist` without being a superuser, and that PostgreSQL reports 23P01.
- *Trap:* a rebuilt SQLite table (4.2) loses its triggers with the old one. Keep them beside
  the indexes in `Table`, so that `rebuild` writes them again, and drop them as triggers.
- *Fails first:* the scenario of H8 over HTTP on both databases, then fifty guests at once:
  one 201, forty-nine 409.

**4.5 The example** · medium · two commits · `cancel-sketch.patch`

- `Cancellation` becomes three optional fields of `Booking`: `cancelledAt`, `cancelledBy` and
  `cancelReason`, each with `@once`. The booking gets the `@no_overlap` of 4.4.
- *The rules are in the sketch*, tried on a copy: 202 checks prove, and 17 new access cases
  hold in Cedar, the evaluator and SQLite. Guests may now update a booking, so each other
  field that they could write gets a rule of its own. The `staff` grant lists these too, or
  staff lose them.
- *Trap:* that a cancelled booking names who cancelled it has to be a rule on the record. On
  the field `cancelledBy` it would never be asked of the result: only fields that move a
  record are (`moves` in `write.rs`). It has a side effect, which is accepted: a cancelled
  booking is closed to everyone but whoever cancelled it.
- *One old case changes its meaning.* "Guests never move or change a booking" asks for
  `update` and expects a refusal. Ask it for `startsAt`, `status` and `note`. The sketch
  leaves it failing on purpose.
- Everyone still sees that a slot is free again, and not who cancelled or why.
- *Migrations:* `proton migrate`, once for each dialect, writes the tables. By hand, fill the
  new fields from the old table before it goes. Then move the three properties and the
  cases about `Cancellation` to the booking.
- The comment about a booking endpoint in `app.cedarschema`, the paragraph in the README and
  the warning in `writes.mdx` go. The warning becomes a recipe.

*Phase 4 is done when* MASTER-PLAN's exit test for M72 passes, with an unauthorized caller, a
deleted row and a revoked token, and the constraints hold for rows inserted by SQL, on new and
upgraded databases.

### Phase 5 · The first hour

**5.1 Account pages in the console** (H17) · medium · two commits

- Pages in `ui/routes.tsx`, beside `login` and outside `Console`: `/reset-password`,
  `/confirm-email-change`, `/invitations/accept` and `/auth/callback`, and a page to ask for a
  new password, linked from sign-in. Use `ui/components/auth/auth-card.tsx`. The endpoints
  exist: `/auth/password/reset/request` and `/auth/password/reset`,
  `/auth/email/change/confirm`, `/invitations/accept`, `/auth/oauth/exchange`.
- The console lives under `/console/`. Compose and `.env.example` point there already. The
  defaults in `config.rs` do not, and one of them is even an address of the API that takes
  only POST. Give these four the prefix. `/auth/email/verify` is the API's and stays.
  Settings still point elsewhere for apps with pages of their own.
- *Commits:* passwords; then the other three.
- *Fails first:* a test that takes each default from `config.rs`, `.env.example` and
  `docker-compose.yml` and finds its page in `routes.tsx`.
- *Done when:* a test in `ui/tests/e2e` opens each link from a caught e-mail and ends signed in.

**5.2 Scopes for an app's own actions** (H19) · medium · one commit

- A migration in `migrations/` and `migrations/sqlite/`, next free number, that drops the list
  of four actions from `access_token_scopes`. SQLite rebuilds the table.
- `access_tokens.rs`: the list there goes too. `authz::proton::known` below it already asks the
  app. `Scope` in `contract.rs` holds a `Target` instead of an `Action`, and `reach` stops
  answering `Nothing` for `Target::Custom`. A scope on a field stays refused.
- *Done when:* a token with `publish` on one channel can publish there and do nothing else.

**5.3 The first hour in CI** (H20) · high · two commits

- First the demo: `docker-compose.yml` builds or names an image that runs Proton apps, and its
  bootstrap follows v2. Then a job that does on a clean machine what a new person does:
  `proton deploy`, start, sign in, make a record, see it as a second person and not as a
  stranger.
- *Settled:* Compose uses the image named in the configuration, else `latest`. Only `main`
  publishes `latest`, so until it has v2 the job runs on an image that it builds itself.

**5.4 Give access in the console** (H29) · medium · one commit

- `packages/records/src/reach.tsx` shows the grants on a record and can end one. Add making one
  (`POST /app/grants`: who, which template, until when), and adding or removing people in a set
  field (`POST /app/members`). Offered only where `manage_access`, or the update rule of the
  field, allows it.
- *Done when:* a browser test gives someone access there, and that person then sees the record.

**5.5 A closed pipe ends quietly** (H21) · low · one commit

- In `main.rs` of `proton-cli`, before the commands that print: give SIGPIPE its normal effect
  back. Not for `serve`, `run`, `mcp` and `agent`, where a closed pipe is a real error. This
  takes `libc`, which `proton-engine` uses already.
- *Fails first:* a test that runs `proton sql examples/proton-app`, closes the pipe after one
  line, and finds "failed printing" in the errors.

### Phase 6 · Speed

**6.1 Order that an index serves** (H22) · medium · two commits · `4-sort.patch`

Measured on a million rows of one tenant, PostgreSQL 18.7, with an index on tenant and field:

| First 50 rows | Today | Changed |
|---|---|---|
| Required field | 65 ms | 0.2–0.4 ms |
| Required field, half way down | not measured | 0.2–0.4 ms |
| Optional field, ascending, as `NULLS LAST` | 66 ms | 0.4 ms |
| Optional field, descending, as two parts: values, then empty ones | not measured | 0.5 ms |
| The example's whole list, rules included | 313 ms | 2.3 ms |

- *Commit 1, required fields:* the patch. `ORDER BY field, id`, with the cursor
  `(field, id) < (…)`.
- *Commit 2, optional fields,* one way for both directions and databases, in `list.rs` where
  `page` is made. Two parts: rows with a value, ordered by field and id with the cursor of
  commit 1, then rows without, ordered by id. A cursor on an empty value needs the second part
  only. The parts go through the `UNION ALL` that `ways` already writes, once for each way. The
  outer query keeps its order and gets a `LIMIT`, because both parts may fill a page.
- Hidden fields keep today's order: sorting by the real value would show it. Descending order
  written as `NULLS LAST` does not help (57 ms), hence the two parts.
- *Fails first:* for every sortable field and both directions, the pages one after another give
  the ids that `ORDER BY (field) IS NULL, field, id` gives in one query. The comparison of the two
  strategies cannot see a wrong order, since both use the same.
- *Done when:* rows, order, cursors and totals are the same as before on both databases.

**6.2 Advice for sorts** (H23) · medium · one commit

- A project does not say what its app sorts by. The gateway of `proton run`
  (`run/gateway.rs`) sees each request: note in `.proton/` which model was sorted by which
  field.
- `advise` and `without` in `advise.rs` both take these sorts, and propose tenant, field and
  id. If only `advise` knew them, Studio would call the new index unused. They are called from
  `main.rs`, `mcp.rs`, `indexes.rs` and `studio/data.rs`.
- *Done when:* a sort without an index is named after one run, and is gone from the advice
  once the index is there.

**6.3 One grant lookup per statement** (H24) · medium · measure first

- Write the lookups of one statement once, as `WITH … AS MATERIALIZED`. Keep it only if lists with
  hidden fields gain a fifth or more on the data of 6.1. Otherwise write the numbers in the log and
  close it.

**6.4 A test that reads plans, not clocks** · medium · one commit

- On 100,000 rows, `EXPLAIN` of a sorted and of a filtered list names an index and no `Sort`. It
  cannot flake on a busy machine.

### Phase 7 · A second wall · high

*Done on 23 December*, smaller than below: for reading only, one login, a script applied by hand. See the log.

Opt-in, for apps whose database others read too (H7). Four commits: ids and platform roles; the
caller; hidden fields; tests and docs.

- `rls.rs` writes `bigint` everywhere: ids take the type of the schema, UUID on Atom. Platform roles
  are read from `platform_roles`.
- The caller comes from the connection's settings, `current_setting('atom.caller', true)`. Without
  one, nothing is visible.
- Hidden fields need a view, since row security works on whole rows.
- Atom connects as the owner, so its own requests pay nothing.
- *Done when:* the example's 60 cases and 50 lists come out the same through a plain database login
  as through Atom, and a connection without a caller sees nothing.

### Phase 8 · Docs that explain it

**8.1 Correct what is wrong** (H33) · low · one commit, docs only

| Where | Says | True |
|---|---|---|
| `architecture/proton.mdx:301` | Atom has `permission_blocks`, `role_assignments` and `direct_policies` | Migration 015 dropped them. Name `platform_roles` and `access_token_scopes`, and `grants` on Proton's side |
| `architecture/proton.mdx:181` | `crates/proton-core/prelude/atom.toml` | It is in `proton/crates` |
| `architecture/proton.mdx:429-443` | The SQL of the booking list, without grants | The real statement looks into `grants` 15 times. Show one of them, and say that the rest is cut |
| `reference/access-model.mdx:43-48` | Grants are read before the plan, and membership is part of the SQL | The other way round: membership and roles are read first and folded in, and grants are looked up by the SQL |
| `reference/access-model.mdx:49-50` | The audit row is in the write's transaction | The event is. The audit row follows the commit (`atom-platform/src/audit.rs:175`) |
| `architecture/proton.mdx:264-277, 294` | Three kinds of caller, in the migration and in the chart | Six, as the same page lists at line 184: also `application`, `workload` and `agent` |
| `architecture/data-model.mdx:89`, `architecture/proton.mdx:405` | Callers have profiles, and a profile can be disabled | Migration 017 dropped them |
| `database.mdx:93-104` | A write reads the record, checks the rule, then writes | One statement writes only where the rule holds, so nothing can slip between. An update is checked again on its result |
| `database.mdx:140-158` | `proton rls` puts the same rules on the tables | Not on an Atom app yet (H7). Say so until phase 7 |

**8.2 Follow a rule all the way** (H31, H32) · medium · two commits

`database.mdx` grows, since the site and Studio both show it.

- Who decides, and when. When Atom starts, Cedar checks the rules and Proton turns them into
  trees of conditions. For each request Atom reads who asks, and Proton fills in their roles
  and writes the SQL. The database decides.
- One example with two permits and a forbid, through each stage: Cedar, the tree of
  conditions, the same tree for a member and for a stranger, the SQL. Copy each from Proton's
  output, never write it by hand.
- A table of what each Cedar form becomes, and a list of what does not compile and what to
  write instead: `containsAny`, `containsAll`, `isEmpty`, `*`, and `like` on a record's field.
  P0212 gets its second meaning.
- *Start from* `atom.html` in the repository's root, which is yours and not in git. Its parts
  "From Cedar to Atom", "one request, one context query, one plan" and "What goes into a plan"
  say most of what is missing. It is from 15 December, so check each sentence against the code.
- *Commit 2:* `architecture/proton.mdx` opens with how it works. Workspaces go to the
  development pages; "Calling the app" and "Limits" go to the reference.

**8.3 Two diagrams** (H34) · low · with 8.2

In Mermaid, as the site draws the others: "How Atom works" in `overview.mdx`, "From a rule to
SQL" in `database.mdx`. Studio shows Mermaid as its text, so the prose has to stand without them.

*Dropped on 23 December, to keep it simple:* draw.io, two more diagrams, and 8.4 (a test that
compares the SQL in the docs with Proton's). The SQL is checked by hand once.

*Phase 8 is done when* someone who has only the guide can say who decides, when a rule becomes
SQL, where a role goes, where grants are looked up, why nothing slips between check and write,
and what does not compile.

### Phase 9 · Closing

- **9.1 Conformance in CI** (H26) · medium: a small job on a SQLite project that runs
  `proton/conformance/explorer.mjs`, with the Atom and Proton programs that the other jobs built.
- **9.2 AMQP in CI** (H28) · medium: a broker beside the tests, given as `TEST_AMQP_URL`.
  `rust.yml` skips `m27_live_amqp_delivery` and `m28_amqp_mtls_local_principal` by name; the
  second also needs client certificates.
- **9.3 `cancelled_requests`** (H27) · high: repeat it on SQLite under load until it fails, and
  fix the cause. After a thousand clean runs, write that down and close it.
- **9.4 The web test** (H30) · medium: the same, with a build running beside it.
- **9.5 Finish** · low: full suites on both databases, the guide and the roadmap brought up to
  date, and a report.

## Decisions

1 and 2 are settled. The others hold as recommended unless you say otherwise, and a session
does not ask about them again.

| # | Question | Answer | Step |
|---|---|---|---|
| 1 | Should access through a deleted parent end by itself? | **Settled: no.** It would take old orders from sellers and history from fleet operators. | 1.4 |
| 2 | Magistrala: may someone who manages one channel, device or rule also choose its group? The group decides who has access: a manager who may not publish on a channel could move it into a group where they may. | **Settled: only with a role of its own.** `group_operator` shapes groups and says what is in them. Moving a record takes this role and the right to edit the record. Whoever has both may move it and gain what the group gives. | 2.2 |
| 3 | Should `proton deploy` refuse a project whose wider access nobody accepted? | Yes, with a flag to go ahead. | 3.1 |
| 4 | Must a client send the revision on models that keep one? | Yes. Optional means that someone forgets. | 4.1 |
| 5 | May the example move cancellations onto the booking? | Yes. It is the only way that a constraint sees them. | 4.5 |
| 6 | Second wall: in this plan or later? | In, after phase 6. Skip it if no app shares its database. | 7 |
| 7 | Should the other Mermaid diagrams become draw.io too? | No. They are for contributors, and a review shows what changed in them. | 8.3 |

Two steps ask before they start, because the answer is not in this file: 5.3 (which image
Compose pulls) and 8.3 (who exports the drawings).

## Not in this plan

- M73 to M77, apart from token scopes (5.2). No-overlap covers one record at a
  time; changes to several records stay with M73.
- Old and new values in update rules. `@once` covers the case at hand without
  touching the four translators that phase 1 brings into line.
- Callers who are not signed in: a feature, and your decision.
- Cedar's validation time, which grows with models × rules (400 models took
  3.1 s). Return to it when a project has more than 200.
- Comparing access for a pull request in CI. It follows easily from 3.1.
- What a hosted product would need.

## Log

| Date | Phase | What happened |
|---|---|---|
| 2026-12-23 | review | Findings merged with what the earlier Studio review left open. This file replaces that review's plan, STUDIO-REVIEW-PLAN.md, which was never committed. Prototypes in a copy outside the repository: longer and nested parents, sums, plain order, moved records. Old and new were run on small apps for each bug: the old compiler disagrees with Cedar on chain, teams and sums, the prototype agrees, on SQLite and PostgreSQL. It fails for a sum under `!` (1.2). Not covered by it: folders in sets (H4), limits on written values (1.2), optional fields in 6.1. Not measured: the cost of the recursion. Nothing in the repository changed but this file. |
| 2026-12-23 | | Parked until the other session on `v2` is done. Next: check the line numbers, then 1.1. |
| 2026-12-23 | | Docs read against the code, and commands of the SQL page run. Added H31 to H35, phase 8 and decision 7; closing is now phase 9. Decision 1 settled. Still parked. |
| 2026-12-23 | | Decision 2 reworded: it named devices, where nothing new is gained. The real cases are channels and rules, tried with Magistrala's rules before and after a move. H12 and 2.2 say so. |
| 2026-12-23 | | Decision 2 settled: a separate role for groups in Magistrala. Tried in a copy, with the per-group variant, which is left out. |
| 2026-12-23 | | Rewritten for sessions at a lower effort: how to work a step, effort, tests and traps for each, and tested patches outside the repository. Sums, parents, the wider fuzzer, moved records and the order of required fields were built and run in a copy; cancellations on the booking in part. Phase 1 now starts with the sums, because the fuzzer builds on their limits. Corrected: the prototype's sums under `!`; moved records, 28 gains where the first prototype found 14; a trusted role in place of a skip (2.2); one rule in the export in place of one per model (1.5); the accepted state is kept in `.proton` (3.1); SQLite tables are not rebuilt for new constraints (H37, 4.2); ending a grant works in the console (H29). New: H36, H37. Still parked. |
| 2026-12-23 | 1.1 | Done, not committed. Run: all Proton suites, clippy, every shipped app, the sums test on both databases (324, 113 and 51 as expected), and five of Atom's app modules on both. Different from the step: the example's read rules have no sums, so the HTTP test asks for a booking of such a service (403, where it was 500) and then lists. In a debug build the old evaluator panics on the overflow before SQL is asked. |
| 2026-12-23 | 1.2 | Done, not committed, as two patches. The fuzzer failed on the old SQL with 1, 2, 6 and 14 differences and passes on both databases now. Added a test for P0183. The sentence about grants went into `tenants.mdx`, where grants are explained. |
| 2026-12-23 | 1.3 | Done, not committed. Different from the step: "fail when no rewritten list found anything" would have failed nearly always, since grants were drawn blind (0 to 0.5 % of rewritten lists had rows), and in some apps grants open only lists that both strategies run alike. Half of the grants are now aimed at a member and a record they can read (10 to 15 % have rows, 60 % in `grants`), callers who see nothing are asked for page sizes only (one world of Magistrala 3 min before, 22 s now), and a run fails when nothing was allowed or no list had a row. CI draws 8 worlds in place of 20: 91 s on four cores. |
| 2026-12-23 | 1.4 | Done, not committed. More than docs: with `deletedAt` declared as a field, the table got that column twice, in two types, so the rule in this step could not work. The field `@soft_delete` names is now the column: an optional time in Unix seconds that only a deletion sets, and the evaluator, prover and Cedar treat such a record as gone. A table that exists already gets a `-- review:` in its migration. |
| 2026-12-23 | 1.5 | Done, not committed. `proton cedar` and only that: the MCP tool `cedar` and Studio's screen still show the set without the added policy, as they are for reading. No case of `proton-app` showed the hole, so the test asks each case again from another tenant. |
| 2026-12-23 | 2.1 | Done, not committed, as two patches. The new isolation test found a bug: creating a record whose tenant the schema fills in, in a request with no tenant, named a column that the SQL did not have; it is refused now. Random worlds left such tenants empty, so the fuzzer never reached those records; it does now. With the tenant condition taken out, the test fails in six apps. `open_to_members` finds nothing in the shipped apps. Audit and explorer pages of Atom itself are not in the test: only the plans that Proton makes. |
| 2026-12-23 | 2.2 | Done, not committed, as three patches. Magistrala: 59 cases, 171 checks. `proton-app`: 227 checks. The first patch alone gives a warning for a function that the second one uses. |
| 2026-12-23 | 2.3, 2.4, 2.5 | Done, not committed, as one patch. In 2.4 the matrix's row is `no role`; screens keep `member` for everyone in the tenant, which is a word of `screens.toml`, so `see-tenant.tsx` stays. In 2.5 the questions were not what took the time: reading the two projects was (278 of 587 ms each for Magistrala, release build), so both are read at once too. |
| 2026-12-23 | 2.6 | Done, not committed. |
| 2026-12-23 | end of phase 2 | All Atom modules on both databases as before (`m27`, `m28`, `m41` need a broker or an EST client, `m25` its own Redis). One PostgreSQL fuzz test failed because two scratch schemas made at the same moment had one name; each has its own now (`pg.rs`). |
| 2026-12-23 | 3.1 | Done, not committed. A review has a checksum of the files it compared, and accepting names it: what changed after it was shown is not accepted (409). The checksum also replaces the counter of the design. A new app counts as accepted once the agent has built it, not while it is being built. `proton agent accept` moves the accepted state only when nothing but that turn's changes is held. Not covered: a test added after the last Accept and then removed. The browser test has a stand-in agent widen a rule in a terminal. |
| 2026-12-23 | 3.2 | Done, not committed. When the agent fails, Studio now says so; it used to pass for no ideas. Pictures of the guide (`access-roles`, `ui-look`) are of before: to be taken again with 8.x. |
| 2026-12-23 | Commits | Phases 1–3 are committed to `v2` in 19 commits, not pushed (3.1's first was split in two). From here on each finished phase is committed, as asked. |
| 2026-12-23 | 4.1 | Done, three units. The diagnostic is `P0184`. A change to a set is counted by a statement of its own, since SQLite cannot write twice in one; if the member is there already, the count is undone with it. Who lost is told the number only if they may read the field. A model without a revision refuses `expected_revision`. The console saves with it and shows the other's change after a 409. |
| 2026-12-23 | 4.2 | Done, two units. A rebuild also serves a new column whose default is worked out (`@created`), which SQLite refuses to add, and it renames in the legacy way: a view on the table, such as `entities`, stopped it. A condition is dropped or replaced by its name, without a person. The diagnostic is `P0185`. Data that Proton makes up is put right where it breaks a condition. |
| 2026-12-23 | 4.3 | Done, one unit. The plan of 4.1 that says who lost now says why: an old revision first, else the field that is set. It is told only to who may change the record. The console leaves out a field that is set. The diagnostic is `P0186`. |
| 2026-12-23 | 4.4 | Done, two units. Checked first, on PostgreSQL 18.7: a plain owner of the database may create `btree_gist` (it is trusted), and the code is 23P01. **The constraint alone is not enough:** fifty at once on PostgreSQL deadlocked, and all got 503. Those who write the same key now queue on an advisory lock before they write. SQLite triggers look only at rows written from then on, which the migration says. The diagnostic is `P0187`. |
| 2026-12-23 | 4.5 | Done, one unit (two could not each keep the example whole). The prover found a gap in the sketch: a guest with a `staff` grant could cancel their own booking late, so the 30 minutes are in the rule of the field too. A booking cannot be created cancelled. 236 checks prove, 70 access cases hold. Tried the upgrade on PostgreSQL and SQLite with an old cancellation and a booking that took its time over: both carry over, and a row inserted by SQL is refused. |
| 2026-12-23 | Commits | Phase 4: 11 commits, `6d44878a` to `7fffdcf4`. All Atom modules pass on both databases but those that need a broker (m27, m28) or an EST client (m41); m25 with its own Redis. Studio's browser test needs an Atom image of the same code: with the old `2.0.0-rc.1` image, the example no longer starts. |
| 2026-12-23 | 5.1 | Done, three units. The links of all four emails are followed in a browser, with a mailbox in the test. The sign-in page offers the providers too, bound to the browser that began. Beside it: the playground listed no operations (it looked for `Query`, Atom says `QueryRoot`). A test server needs `ATOM_RATE_LIMIT_ENABLED=false`. |
| 2026-12-23 | 5.2 | A scope names any action of the app's own, on every record or one; those Atom checks for itself (`manage_access` and the like), a field's and unknown ones are refused with a 400. Migration 018. The console's field takes any name. m68, m60, m67, m19, m21 pass on both databases; Proton core and clippy clean. |
| 2026-12-23 | canvas | Kept shared with a hosted product: `packages/canvas` names no host, and the product takes it from this repository at a fixed commit, by path. So its paths, `AtomCanvas`, `Editor`, `annotate`, `pins` and the events stay as they are, or change with that product told. Its browser tests pass (edit, templates, drafts) and now run in CI. |
| 2026-12-23 | 5.3 | The Compose demo starts on v2 and signs in (tried); its bootstrap no longer sets fields that Atom drops. `scripts/first-hour.mjs`: `proton deploy`, start, sign in, make a record, seen by a member and refused to a stranger; passes here in 15 s and is a CI job on an image built there. |
| 2026-12-23 | 5.4 | "Give access" on a record: which grant, to whom, until when. `/app/models` names the templates that give something on each model. Browser test on `examples/proton-app`. Left out: people in a set field, because no call returns who is in one; that needs a read first. |
| 2026-12-23 | 5.5 | `proton sql … \| head -1` ends without a word, with exit code 141. By unwinding, not by SIGPIPE as planned: a signal would leave behind the database that `test --pg` started. |
| 2026-12-23 | 5 | Committed on `v2`: cabb2480 to b8860d5f, with 8.1, 8.2 and the one diagram of 8.3. All suites pass on both databases, Studio 32 browser checks, console 19. |
| 2026-12-23 | 6.1, 6.4 | Any page of a sorted list reads an index: 0.05 to 0.24 ms on a million rows, required and optional fields, both directions. An optional field is read in two parts only where an index holds it. New check in the fuzzer: pages one after another are in the order of one query; seen to fail when broken. A test reads PostgreSQL's plan: fewer than 1,000 rows touched of 100,000. |
| 2026-12-23 | 6.2 | Dropped, to keep it simple: it needed the gateway to read every request. The guide says which index a sorted list wants. |
| 2026-12-23 | 6.3 | Measured and closed: the 15 grant lookups of a booking list take 0.1 to 0.2 ms together, 5.7 ms for a caller with 5,000 grants, of 200,000 bookings. |
| 2026-12-23 | 9.1 | `proton/conformance/run.mjs` starts Atom and Studio's server on one SQLite database and compares them: 34 questions, no difference, on PostgreSQL too. In CI beside the first hour. The check alone no longer ran on an app without seeds. |
| 2026-12-23 | 9.2 | m27 delivers to a real RabbitMQ on both databases, here and in CI. m28 stays manual: it needs a FluxMQ broker with certificates made beforehand. |
| 2026-12-23 | 9.3 | Cause: with a `BEGIN` of one's own, SQLx waits once more after SQLite began, and a caller who goes away there leaves the transaction open. Fixed by b80cf3c0, a day after the failure. 120 runs under load since, 36,000 transactions given up: none left open. |
| 2026-12-23 | 9.4 | Six full web runs under a load of 23: all 273 tests pass each time. Not seen again, closed. |
| 2026-12-23 | 9.5 | Full suites on both databases: 318 Proton tests, 118 runs of Atom's modules, Redis and RabbitMQ beside them, 273 web tests, 32 checks in Studio, the console and the canvas in a browser. Not run: m28 (broker certificates) and m41 (the EST client is not on this machine; CI has it). Left: people in a set field in the console, pictures of the guide to take again (`access-roles`, `ui-look`), no page in the console to ask for another email address. |
| 2026-12-23 | 7 | `proton rls --to <login>`: a separate database login reads as the caller it names (f99c9b99 to a784907a). Compared with the evaluator for every caller, tenant and test record of the shipped apps, and with running Atom over HTTP. 200,000 visible rows: 0.4 to 1.7 s a query. The login chooses the caller, so it is for trusted programs. |
| 2026-12-23 | 7 | Found on the way: `entity X in [Tenant]` with an optional tenant field lost its tenant guard when `@tenant` stood in another file. In the example app, a stranger could list every marketplace's files. Fixed in acfaa06e, with a test that fails without it. |
| 2026-12-23 | review | A review of the 47 commits found two bugs and three gaps, fixed in 226a4159 to a74cff6e: `proton rls --to` refuses a login with rights from elsewhere, the queue of `@no_overlap` is per tenant, a set change answers with its revision, `writes_imply_reads` covers the revision, and the guide says that a database has one such login. |

# How fast Atom answers

Measured on 27 December 2026 with the load tool of this repository, `a page and actions` on 31 December, and
`operation: exists` and `count`, and [jobs](#jobs), on 1 January 2027. Use the figures to see what a change costs, on one machine. They are
not a promise for another one.

```sh
cargo run --release -p atom --example load                       # SQLite
DATABASE_URL=postgres://… cargo run --release -p atom --example load   # an empty database
```

The options are at the top of `crates/atom/examples/load/main.rs`. `--json` writes the figures to compare
with later. `m78_statement_counts` checks in CI, on small tables, that each case takes the
statements below however long the page is, and that no list reads a whole table.

**Machine.** AMD Ryzen 7 PRO 5850U, 16 threads, 15 GB, NVMe disk. The clients, Atom and PostgreSQL
18.4 (in Docker, default settings) share it. Release build without link-time optimization.

**Data.** 100,000 each of notes, documents, pages and tickets in one tenant, and 10 tickets in
another. The caller owns 1,000 notes, holds 40 documents directly and through three teams, and
reads folders eight deep. Rows take 42 MB and their indexes 87 MB on PostgreSQL, 31 and 55 MB on SQLite.
The ids are random UUIDs, which is most of the index.

Every request is a whole one: TCP, session, roles, rule, rows. One client asks one request after
another, 16 do so at once.

## SQLite

| Case | Statements | Plan ms | p50 ms, 1 | p95 ms, 1 | a second, 1 | p50 ms, 16 | p95 ms, 16 | a second, 16 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| owned: a page | 3 | 0.03 | 0.5 | 0.5 | 2118 | 2.0 | 2.4 | 7707 |
| owned: a page and actions | 4 | 0.02 | 0.7 | 0.8 | 1468 | 2.9 | 3.3 | 5469 |
| owned: a search | 3 | 0.05 | 2.9 | 3.2 | 343 | 11.8 | 15.6 | 1285 |
| shared: a page | 3 | 0.10 | 1.1 | 1.2 | 923 | 4.4 | 5.0 | 3585 |
| shared: a page and total | 4 | 0.10 | 1.6 | 1.9 | 627 | 6.5 | 7.3 | 2441 |
| nested: a page | 3 | 0.16 | 2.0 | 2.2 | 495 | 8.1 | 9.2 | 1964 |
| broad: a page | 3 | 0.02 | 0.5 | 0.6 | 1938 | 2.1 | 2.4 | 7537 |
| broad: a page and total | 4 | 0.02 | 4.3 | 4.6 | 232 | 16.9 | 20.3 | 917 |
| uneven: a small tenant | 4 | 0.02 | 0.5 | 0.6 | 1999 | 1.9 | 2.1 | 8497 |
| owned: a summary | 3 |  | 0.5 | 0.6 | 2004 | 1.9 | 2.1 | 8323 |
| broad: a summary | 3 |  | 11.3 | 11.7 | 88 | 43.8 | 57.4 | 342 |
| one record | 3 | 0.04 | 0.5 | 0.6 | 1947 | 1.9 | 2.2 | 8357 |
| decision: allowed | 3 |  | 0.5 | 0.6 | 2007 | 1.8 | 2.0 | 8911 |
| decision: denied | 3 |  | 0.5 | 0.6 | 2028 | 1.8 | 2.0 | 8885 |
| create | 3 |  | 0.5 | 0.6 | 1902 | 3.8 | 7.4 | 2900 |
| update: apart | 5 |  | 0.6 | 0.8 | 1497 | 5.5 | 8.0 | 2068 |
| update: broad | 5 |  | 0.6 | 0.9 | 1470 | 5.3 | 6.6 | 2191 |
| contended: one record | 5 |  | 0.7 | 0.8 | 1471 | 5.3 | 8.3 | 2198 |
| writes: apart | 6 |  | 0.7 | 0.9 | 1374 | 6.0 | 8.3 | 1927 |
| operation: Rust | 9 | 0.02 | 0.9 | 1.1 | 1052 | 8.5 | 10.7 | 1356 |
| operation: script | 9 | 0.02 | 1.2 | 1.5 | 781 | 11.7 | 13.9 | 993 |
| operation: exists | 5 | 0.02 | 0.6 | 0.8 | 1628 | 4.5 | 7.8 | 2660 |
| operation: count | 5 |  | 3.6 | 4.1 | 272 | 36.6 | 38.8 | 303 |
| writes: one record | 6 |  | 0.7 | 0.9 | 1333 | 6.1 | 8.1 | 1930 |
| Rust: one record | 9 | 0.01 | 1.0 | 1.2 | 1009 | 8.5 | 9.7 | 1369 |
| script: one record | 9 | 0.01 | 1.2 | 1.5 | 787 | 11.4 | 13.1 | 1019 |

## PostgreSQL

| Case | Statements | Plan ms | p50 ms, 1 | p95 ms, 1 | a second, 1 | p50 ms, 16 | p95 ms, 16 | a second, 16 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| owned: a page | 3 | 0.03 | 1.1 | 1.4 | 913 | 4.0 | 5.1 | 3670 |
| owned: a page and actions | 4 | 0.03 | 1.6 | 1.8 | 619 | 5.2 | 6.3 | 3015 |
| owned: a search | 3 | 0.05 | 3.3 | 3.6 | 299 | 8.9 | 11.7 | 1735 |
| shared: a page | 3 | 0.10 | 2.5 | 4.1 | 369 | 7.1 | 9.6 | 2158 |
| shared: a page and total | 4 | 0.10 | 5.4 | 5.8 | 184 | 15.1 | 18.7 | 1033 |
| nested: a page | 3 | 0.15 | 3.1 | 6.1 | 275 | 8.6 | 12.1 | 1770 |
| broad: a page | 3 | 0.02 | 1.2 | 1.5 | 791 | 3.8 | 4.7 | 4115 |
| broad: a page and total | 4 | 0.03 | 7.3 | 7.8 | 136 | 19.3 | 23.3 | 813 |
| uneven: a small tenant | 4 | 0.02 | 1.4 | 1.6 | 690 | 4.4 | 5.3 | 3570 |
| owned: a summary | 3 |  | 1.3 | 1.6 | 786 | 3.7 | 4.9 | 3962 |
| broad: a summary | 3 |  | 15.7 | 16.2 | 64 | 44.0 | 50.5 | 360 |
| one record | 3 | 0.04 | 1.3 | 1.8 | 721 | 4.0 | 4.9 | 4010 |
| decision: allowed | 3 |  | 1.3 | 1.7 | 746 | 4.0 | 4.9 | 3992 |
| decision: denied | 3 |  | 1.3 | 1.5 | 742 | 4.0 | 5.0 | 3916 |
| create | 3 |  | 4.8 | 5.5 | 205 | 5.4 | 8.1 | 2758 |
| update: apart | 5 |  | 4.4 | 5.5 | 236 | 8.3 | 9.1 | 2014 |
| update: broad | 5 |  | 5.1 | 5.7 | 198 | 8.3 | 9.1 | 2019 |
| contended: one record | 5 |  | 4.9 | 5.5 | 202 | 67.0 | 71.0 | 236 |
| writes: apart | 6 |  | 2.9 | 3.4 | 354 | 6.4 | 7.4 | 2473 |
| operation: Rust | 9 | 0.02 | 2.9 | 3.8 | 330 | 8.0 | 9.4 | 1950 |
| operation: script | 9 | 0.02 | 3.7 | 4.5 | 266 | 8.9 | 10.6 | 1786 |
| operation: exists | 5 | 0.02 | 1.5 | 1.7 | 679 | 4.6 | 5.5 | 3457 |
| operation: count | 5 |  | 8.5 | 9.3 | 117 | 22.1 | 26.0 | 724 |
| writes: one record | 6 |  | 2.8 | 3.4 | 356 | 35.9 | 38.0 | 445 |
| Rust: one record | 9 | 0.02 | 3.1 | 3.8 | 319 | 41.6 | 43.8 | 383 |
| script: one record | 9 | 0.02 | 3.5 | 4.2 | 283 | 47.8 | 50.7 | 332 |

## What the first measurement found

| Cause | Change | Before | After |
| --- | --- | --- | --- |
| All SQLite connections shared the lock of one page cache, so reads ran nearly one at a time | Two compile options of the bundled SQLite | 1153 decisions a second with 16 clients | 3,850 |
| SQLite planned a statement anew for each bound value | It is built without `STAT4` | 3,850 | 8911 |
| PostgreSQL kept one plan for every word searched | Searches and totals are not kept prepared | 97 searches a second with 16 clients, p95 294 ms | 1735, 12 ms |
| Reading one record by its id first counted all the caller holds | A list that names ids only checks them | 306 a second on PostgreSQL, 454 on SQLite | 721, 1947 |
| An update was committed, then its audit row was | One commit, the audit row in a savepoint | 121 a second on PostgreSQL | 236 |
| A page of what a caller owns gathered and sorted all it owns | Where owners alone read, it is read from an index on the owner and the sort field | 206 pages a second on SQLite, 277 on PostgreSQL | 2118, 913 |
| What a caller holds through grants was looked up three times for a page | Once, in a materialized CTE | 687 shared pages a second on SQLite, 259 on PostgreSQL | 923, 369 |
| Of 16 who changed one record at once, some were undone until they gave up (503) | Those undone try again one at a time | Failed | 236 a second, none refused |

## Code of an app's own

Measured on 28 December 2026, on the same machine and data. The rows from `operation: Rust` on are
from then, but for `exists` and `count`; the others were measured again and stayed within what differs from run to run.

`writes` is `/app/write` with an update and a create. `operation` does the same and reads the record
first, in Rust and as a script. It takes three statements more: whether the caller may run it, that
read, and its own event.

| | Without the script engine | With it | With one script loaded |
| --- | ---: | ---: | ---: |
| The binary, stripped | 75.9 MB | 80.7 MB | |
| Ready again on a database that is there | 75 ms | 75 ms | 75 ms |
| Memory at rest | 42 MB | 44 MB | 47 MB |

What a script costs a call:

| | A call | Operations a second, SQLite, 16 clients |
| --- | ---: | ---: |
| A new engine for each call, started when it comes | 0.55 ms | 763 |
| Atom's own part of it and the scripts as bytecode, engines started before there is a call | 0.3 ms | 993 |
| The same in Rust | | 1356 |

The engine used to start while the transaction was open, and SQLite's one writer waited for it.

**Isolation on PostgreSQL.** The same operation at two levels, 16 clients, each on its own records:

| | `REPEATABLE READ` | `SERIALIZABLE` |
| --- | ---: | ---: |
| `/app/write` | 2534 a second | Refused: 503 after all attempts |
| An operation in Rust | 1992 a second | Refused: 503 after all attempts |
| One record for all | 370 a second | 366 a second |

**Holding a record.** `hold` is for limits over several records. Of two operations that hold one record,
the second runs again after the first, at `REPEATABLE READ`. An operation that holds a record, reads it
and creates another, beside one that changes the record in place of holding it. Operations a second with
16 clients, all measured in one run:

| | Changes it, SQLite | Holds it, SQLite | Changes it, PostgreSQL | Holds it, PostgreSQL |
| --- | ---: | ---: | ---: | ---: |
| Each its own record | 1196 | 1498 | 1591 | 2109 |
| One record for all | 1195 | 1575 | 351 | 407 |

No request was refused. It takes 7 statements, and the change 9.

**Asking about records.** `operation: exists` and `operation: count` are one question of an operation about 100,000
records, with the answer in its result. `exists` is a list that stops at the first record, and takes no longer than
the operation around it: it needs no SQL of its own. `count` reads them all.

**Starting a job.** One statement more, in the transaction of the operation. All three in one run:

| | Statements | p50 ms, 1, SQLite | a second, 16, SQLite | p50 ms, 1, PostgreSQL | a second, 16, PostgreSQL |
| --- | ---: | ---: | ---: | ---: | ---: |
| `operation: Rust` | 9 | 0.8 | 1490 | 1.9 | 2018 |
| `operation: starts a job` | 10 | 0.9 | 1419 | 2.3 | 2080 |

What was decided from this:

- **QuickJS stays, and scripts are the default way to add code.** 0.3 ms is less than one commit on
  PostgreSQL. Moving an operation to Rust gives 10% there and a third on SQLite, under full load.
- **V8 is not needed.** The time goes to statements, not to JavaScript.
- **Operations run at `REPEATABLE READ`**, as every write of Atom. `SERIALIZABLE` refuses requests that
  have nothing to do with one another. So a record that an operation only reads may change before it
  commits: the guide says to write with the revision that was read, and to hold limits with `@check`, or
  with `hold` where they are over several records.

## Jobs

> The figures of this section and the next were taken with the databases in memory, and PostgreSQL without `fsync`. On a
> disk, each commit waits for it, so jobs a second are fewer. They are being measured again.

Measured on 1 January 2027, with `--only jobs`: an operation in Rust that changes the record of the job, run by the
worker of one process, four at once. An app that declares no jobs has no worker and no statement more.

| | SQLite | PostgreSQL |
| --- | ---: | ---: |
| One look for work, which a process does each second | 0.04 ms | 0.3 ms |
| The same with 100,000 jobs that wait for later | 0.04 ms | 0.3 ms |
| The same behind 10,000 due jobs of a frozen tenant | 3.2 ms | 12.6 ms |
| The clock strikes in 10,000 active tenants | 26 ms | 352 ms |
| Jobs a second, one in each of 10,000 tenants | 731 | 615 |
| Jobs a second beside a person who writes without a pause | 254 | 704 |
| A write of that person, p50 and p95 ms, before | 0.6, 0.7 | 1.3, 1.8 |
| The same while the jobs run | 0.6, 1.7 | 1.9, 2.1 |

- **No quotas for a tenant.** A backlog hardly delays what people do: SQLite's one writer goes to them in turn, and
  the jobs take longer.
- **One subquery for each job's tenant.** With `OR EXISTS`, PostgreSQL read all tenants each time it took a job: 174 a
  second in place of 615.

### Jobs for your own server

Measured on 1 January 2027, with `--only workers`: servers that take jobs over HTTP, in the same process.

| | SQLite | PostgreSQL |
| --- | ---: | ---: |
| 100 servers that wait, share of one processor they add | 0.2 % | 0.2 % |
| Connections to the database in use meanwhile, at most | 1 | 2 |
| From the start of a job until a waiting server has it, p50 and p95 ms | 0.5, 0.9 | 2.1, 5.5 |
| Jobs a second, taken and done by 16 servers | 1,636–1,695 | 1,028–1,085 |

A waiting request holds no connection: the tests have servers wait on a pool of one while others write.

## Functions

Measured on 1 January 2027, with `--only functions`: a function that asks a service on the same machine and then runs an
operation that creates a record.

| | SQLite | PostgreSQL |
| --- | ---: | ---: |
| Functions a second, 64 at once, of a service that answers after 1 s | 59 | 58.6 |
| A write beside them, p50 and p95 ms, before | 0.50, 0.65 | 1.4, 1.7 |
| The same while they wait | 0.61, 0.84 | 1.6, 2.0 |

With a service that answers at once, on SQLite, such a call takes 3.6 ms for one client and 919 a second are done for 16
clients, in 14 statements. An operation in TypeScript takes 1.1 ms. 64 functions that wait, with the 64 connections of their
callers, take 43 MB.

**Each open connection used to take 3.5 MB**, whatever it was used for: the server copied all of Atom's routes for each
one. The routes are now shared. The same 64 connections took 239 MB before.

## A caller in 1,000 tenants

Measured on 28 December 2026, median times in milliseconds. Atom used to ask about the audit log and the
API endpoints for each tenant in turn, and now asks for all of them in one query.

| | SQLite | PostgreSQL |
| --- | ---: | ---: |
| One page of 100 tenants | 14 | 40 |
| All pages, as the typed clients fetch them | 150 | 452 |
| `/audit-logs`, before and after | 44, 10 | 340, 12 |
| `/api-endpoints`, before and after | 46, 12 | 364, 13 |

Listing the tenants stays as it is. The query has a parameter for each tenant, and SQLite takes 32,766,
PostgreSQL 65,535. More than 1,000 were not measured.

## Studio's memory under load

Checks of changed rules with six clients asking for other pages, on an app of 24 models, 28 December 2026:

| | Other requests a second | A check beside them | Memory after |
| --- | ---: | ---: | ---: |
| glibc's own heaps | 1,230 | 15 ms | 160 MB |
| Two heaps for all threads | 270 | 63 ms | 99 MB |
| Four | 536 | 12 ms | 119 MB |
| **glibc's own, given back after 2 quiet seconds** | 1,180 | 15 ms | 75 MB |

## Upgrade and restore, at 1,000,000 records

A small app was installed, filled, upgraded by a migration that adds a column, changes a length
check and builds an index, killed with `kill -9` during it, started again, backed up while it ran, and
restored elsewhere. The records, a stored file, sign-in, membership and 4 waiting events agreed
after each step. No data was lost: a killed migration leaves nothing behind.

| Step | SQLite | PostgreSQL |
| --- | ---: | ---: |
| Start with the upgrade, after the kill | 5.6 s | 1.6 s |
| Backup of the running database | 0.4 s | 2.3 s |
| Restore | A copied file | 5.3 s |
| Start on the restored database | 0.1 s | 0.2 s |

SQLite copies the table to change a check. That took 19.0 s before migrations had a 64 MB page
cache: the random ids are written all over their index.

## Studio and the console, on a large app

Measured in headless Chrome against release builds: a project of 60 models with two rules each, on
SQLite with 1,000,000 orders, 100,000 people and 2,000 tenants.

| Studio | Time |
| --- | ---: |
| Open Data, Access, UI or Review | 155 to 315 ms |
| Open Design, with 60 models on the diagram | 700 ms |
| Zoom and drag the diagram | 60 frames a second |
| Open the table of 1,000,000, or its next page | 70 to 90 ms |
| Sort that table; find text in it | 0.4 s; 0.3 s |
| A field added in a file, to it being shown | 360 ms |
| A rule changed, to all 846 checks proved again | 0.2 s, was 7.1 s |

`atom prove` on this project went from 4.4 s to 0.6 s: models with alike rules ask the solver the
same (2,464 questions, 87 of them different), and Cedar and the tables that try its answers were set up again for each example.

| Console | Time |
| --- | ---: |
| Sign in, to the dashboard | 370 ms |
| Open any page | 120 to 380 ms |
| Pick one tenant of 2,000, to its first records of 500,000 | 50 ms |
| The total of those, which the page does not wait for | 2.0 s |

## Making an app's UI

Measured on 31 December 2026 with release builds of the command line, on SQLite: `examples/shop` with 62 items, and
`examples/lending`. Other work ran on the machine, so old and new took turns.

| What an agent or a developer waits for | Before | After |
| --- | ---: | ---: |
| `atom ui test`, shop: 13 pages | 21 to 30 s | 6 to 8 s |
| `atom ui test`, lending: 14 pages | 27 s | 6 s |
| A changed rule, to the app running with it | 2.9 to 3.4 s | 1.2 to 1.4 s |
| A new project's app and UI, npm's downloads kept from another | 51 s | 5 s |
| A list of 50 records with buttons in each row, to its last answer | 51 requests, 330 ms | 1 request, 20 to 45 ms |

`ui test` opens three screens at once, each in a browser of its own. What it asks the API itself takes one sign-in
of each person; each visit in the browser is a sign-in of its own. It found the same planted faults, in the same
order, as one after another.

## What the figures say

- **Requests run at once.** With 16 clients both databases answer 4 to 5 times as many reads as with
  one. Clients, server and database share 8 cores, and SQLite has 5 connections.
- **Writes to SQLite take turns**, as its one writer does. PostgreSQL commits several at once.
- **Planning is not worth a cache.** The longest rule takes 0.16 ms to compile.
- **Totals are the dearest part of a page** over many records: they count them all. Ask for one
  only where it is shown.
- **An own list costs the same however much its owner holds**, with an index on the tenant, the
  owner and the sort field. Without one, or where others read some records too, what the caller
  holds is gathered and sorted for each page.
- **A summary reads every record it counts.** 100,000 tickets in two groups take 11 to 16 ms.

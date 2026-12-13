# Digest delivery evidence

[Plan and owners](IMPLEMENTATION-PLAN.md#baseline-and-delivery-slices) · 13 December 2026. The base contained files, identity, AppSpec, PKI, SDK and runtime roles. It lacked digest tables, routes, runner, consent ledger and screen. Local staging was approved for this iteration. S2 and P1 track what remains unverified for a hosted release.

| ID | Acceptance | Implementation and check | Result | Remaining gate |
|---|---|---|---|---|
| A0 | Isolated worktree, original strategy and lineage | cmp, git ls-files, git log, git write-tree, git diff --check | Byte-identical proposal, upstream base unchanged. See checkpoints below | GitHub signatures verified |
| A1 | Create, update, pause, progress, private history, usage and decisions | src/agents/handlers.rs, ui/app/(admin)/agents, scripts/agents-e2e.py | Passed, including Chromium through Next.js with real sign-in, upload, save, citation download, approval, sink and deletion | None locally |
| B1 | Bounded private UTF-8, deduplication, provenance, corrected preference | src/agents/knowledge, tests/agents_knowledge.rs, process test | Passed across revisions and tenants, including selected files outside the top six | None locally |
| B2 | Keyword fallback and optional semantic scores | knowledge/ranking.rs, agents_knowledge | SQLite and PG16 with and without vector passed, including English synonym ordering | Broader relevance unmeasured |
| B3 | Deny scoped, cross-tenant, suspended, disabled, deleted and stale data | src/auth.rs, agents/{handlers,workflow}, tests/agents_workflow.rs, scripts/agents-e2e.py | Passed with pinned scoped service token, forbidden self-mint, controlled claim and history stalls, revocation after approval and injection fixture | S2 for real model |
| C1 | Unique occurrences, fencing, bounded retries, cancellation and caps | workflow/{schedule,mod,records}.rs, agents_workflow and process test | Passed DST, missed dates, concurrent claims, stale leases, rate-limit backoff, budget failure and pause | None locally |
| C2 | Exact one-use consent and trusted delivery | workflow/delivery.rs, tests/agents_workflow.rs and loopback SMTP | Passed altered, rejected, expired and replayed approval, mailbox change, competing dispatch, purge and lost acknowledgement. Process kill after DATA produced outcome_unknown without replay | Operator reconciliation required |
| C3 | IDs, metrics, validation, graceful stop, disable | src/{runtime,metrics}.rs and scripts/agents-e2e.py | Invalid model, cost cap and TLS settings rejected. Restart, metrics scrape, disabled routes and rollback passed | Hosted telemetry |
| D1 | Real adapter, destination and output limits, price and rate errors | agent/src/provider.ts, agent/tests/worker.test.mjs | Simulated OpenAI responses passed including oversized, redirect and invalid evidence paths | Live model S2 |
| D2 | Strict Node and Worker package | pnpm --dir agent typecheck, lint, test, run dry-run | Passed 14 tests including 13 workerd, Wrangler 44.91 KiB / 11.61 KiB gzip | Deployed Worker S2 |
| E1 | Two tenants, restart waiting for consent, correction, unattended daily run and deletion | bash scripts/agents-local.sh, scripts/agents-workerd.mjs | Real Rust, SQLite, Node, scheduled workerd via loopback and local SMTP passed. Also exercised the guide commands with a deterministic model | S2 for hosted path |
| E2 | Rust quality and contract gates | cargo fmt --check, cargo clippy --locked -- -D warnings, bash scripts/check-{db-boundary,v1-contracts,vendored-proto}.sh, python3 scripts/test-v1-contracts.py | Passed formatting, lint, boundary, proto, hashes, 12 contract tests and 25 HTTP contract cases | None locally |
| E3 | Fresh DB per binary, upgrades, agents disabled, collections and AppSpec | .github/workflows/rust.yml, tests/agents_upgrade.rs | 84 binaries on each backend passed with the logging rerun below. SoftHSM restore and seven PKI smoke binaries passed | Hosted CI |
| E4 | UI, SDK, docs, API and diagrams | frontend.yml, sdk-ts.yml, pnpm --dir docs build, Redocly and Mermaid parse | UI lint, 138 tests and build passed, SDK lint, typecheck, 44 tests and build passed. Docs Worker typecheck, 68 static pages, 11 diagrams, 17 local guide destinations and 13 local roadmap references including anchors passed | Three existing OAuth redirect warnings |
| E5 | Concurrent load and queue recovery | scripts/agents-e2e.py | Measured below | Hosted capacity |
| E6 | CI and independent review | .github/workflows/{agents,frontend}.yml, git diff and focused re-review | Both target feat/universal-backend. Independent reviewer confirmed fixes for runner scope, stale sources and cancellation (3b006d61 and 658062ed), retested on PG18.7 and SQLite. Local proxy isolation fix re-reviewed | Hosted CI |
| S1 | Local staging, recovery, consent, removal and disable | scripts/agents-staging.py, scripts/agents-e2e.py, scripts/agents-workerd.mjs | Passed on fresh SQLite and PG18.7 with pgvector. Provider responses simulated. One matching sink receipt per exercise, no duplicates | None for local staging |
| S2 | Hosted Worker, approved model, sink and rollback | [Staging commands](../../../docs/content/docs/agents/operations.mdx#staging-smoke-test) | Deferred. No hosted environment, paid API call or real email | Real provider behavior, cost and hosted runtime |
| P1 | Canary, capacity, rollback and release decision | [Operations](../../../docs/content/docs/agents/operations.mdx) | No deployment | Passing S2 for hosted mode, sustained target throughput and approved queue, latency and spend thresholds |

## Local conditions and measurements

Linux x86-64, Rust 1.95, cc with bundled LLD, Node 24, debug symbols and incremental compilation off. Built with `cargo test --locked --no-run`. Ran the resulting library, main and integration executables with `--include-ignored --test-threads=1` on fresh PostgreSQL 15.13 databases and SQLite files with `ATOM_TEST_BACKEND=sqlite`. Each concurrent lane had its own disposable Redis server and SoftHSM directory. Redis was flushed between binaries. As in CI the two live AMQP binaries were compiled only. Each backend reported 1,143 cases including backend-specific early returns. Both object_coordination runs initially encountered a tracing subscriber conflict because the host sets RUST_LOG. Both complete binaries passed unchanged with `unset RUST_LOG` as in CI. Additional PostgreSQL 18.7 runs passed upgrade, workflow, knowledge, collection authorization, AppSpec and object coordination.

After the material fixes, one synthetic Markdown note, four parallel submissions in one tenant, SQLite restart and four sequential deterministic Node processes took 2.946 seconds including restart, 1.358 reports/s and zero failures under concurrent test load. Enqueue took 55, 69, 85 and 119 ms. The queue was populated after 122 ms, restart took 305 ms. A separate four-run race with two claimants yielded one lease. Cancellation and drain took 411 ms. The final one-command rerun with the cancellation display correction completed four reports in 2.052 s, 1.950 reports/s, including 225 ms for restart, with zero failures. Neither sample can size hosted execution.

## Local staging · 13 December 2026

One synthetic 33-byte note, one tenant, default HTTP rate limits, Node 24, workerd via Miniflare and an intercepted model response. The burst uses four concurrent clients. The origin was killed after enqueue, restarted to drain the queue, restarted again during approval and finally disabled. The fixture checks replay denial, removal, redaction, one matching exported message and readiness after rollback. P50 and p95 use nearest rank from each submission to the first observed preview, including queuing and restart.

| Workload | p50 | p95 | Drain from first submission | Reports/s | Failures / retries |
|---|---:|---:|---:|---:|---:|
| SQLite, 20, accelerated trigger | 5.252 s | 7.617 s | 7.992 s | 2.503 | 0 / 0 |
| PostgreSQL 18.7 with vector, 20, accelerated trigger | 5.053 s | 8.057 s | 8.643 s | 2.314 | 0 / 0 |
| SQLite, 4, two seconds between submissions | 1.066 s | 2.043 s | 7.066 s | 0.566 | 0 / 0 |
| PostgreSQL 18.7 with vector, 3, 60 s between triggers | 67.773 s | 126.869 s | 126.869 s | 0.024 | 0 / 0 |

The last sample used the staging HTTPS client with a temporary trusted TLS listener on loopback, an initial five-second timer delay after restart and two measured 60-second gaps. Worker-to-Rust calls used the local loopback bridge. Three jobs measure cadence only. The short batch and initial timer phase do not predict sustained throughput.

The four-run paced sample peaked at one observed queued job. Each 20-run burst peaked at 20. At the fixture tariff the successful drafts totaled 2,340 micro-USD per burst. There was no provider charge. Reproduce the bursts and paced exercise using the [operations guide](../../../docs/content/docs/agents/operations.mdx#staging-smoke-test). One configured cron has at most 60 claim opportunities per hour and one active lease per tenant. The default three-attempt allowance is 4,608 micro-USD per run. No sustainable hosted rate is established.

## Checkpoints and resume

GitHub signed the preserved checkpoints after local GPG pinentry failed. The strategy (`9fe9343d465949127d0bbc437e141de98b25c26e`) has the [recorded base](IMPLEMENTATION-PLAN.md) as its only parent. Planning (`717567cde58162fc7ac254bf3aef33af03947615`) adds exactly the four companion files. Native `00c8726e`, runner `499e6f7f`, integration `7453955f` and reviewed fixes `3b006d61`, `658062ed` follow. GitHub's signed file API creates regular files. Invoke the scripts through bash, python3 or node as documented.

The full matrix followed the material fixes. After the final history correction the affected workflow binaries, one-command exercise, Chromium walkthrough, operations examples, formatting and locked Clippy passed again. The new staging checks also passed with an unusable HTTP proxy and no loopback bypass configured. The independent reviewer confirmed that the fixture now uses a direct connection and reviewed paced submissions. Local paced checks now poll once per second to stay within the normal request limits. Inspect the signed series with `git log --oneline 787783d11f3f59d0706d17f325942e02211b2d31..HEAD`. No PR, merge or deployment. Keep hosted mode disabled until S2 and P1 are qualified.

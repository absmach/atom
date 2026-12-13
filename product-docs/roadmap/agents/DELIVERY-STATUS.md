# Digest delivery evidence

[Delivery slices](IMPLEMENTATION-PLAN.md#baseline-and-delivery-slices) · 13 December 2026. The fetched base had files, identity, AppSpec, PKI, SDK and runtime roles. It lacked digest tables, agent routes, runner, consent ledger and UI. The following checks are local unless explicitly labeled otherwise.

| ID | Acceptance | Implementation and check | Result | Open gate |
|---|---|---|---|---|
| A0 | Strategy identical, master plan preserved | cmp and git write-tree, see [plan](IMPLEMENTATION-PLAN.md) | Strategy-only tree A and four-file delta B verified | GPG pinentry failed, no commits |
| A1 | Version, edit, pause, progress, history and usage | src/agents/handlers.rs and ui/app/(admin)/agents, Chromium exercise | Chromium and 138 UI tests passed. Browser uploaded, saved, polled, downloaded citation, approved, deleted | Passed |
| B1 | Private UTF-8, provenance, deduplication and separate preference | src/agents/knowledge, tests/agents_knowledge.rs, scripts/agents-e2e.py | Corrected preference, replacement and cited answer passed | Integration matrix |
| B2 | Optional semantic ranking and keyword fallback | knowledge/ranking.rs, PostgreSQL with and without vector, SQLite | Passed on isolated PG16 with and without extension and SQLite, including synonym ordering | Broader relevance unmeasured |
| B3 | Deny cross-tenant, scoped, frozen, suspended, deleted, injection and stale evidence | tests/agents_{workflow,knowledge}.rs, scripts/agents-e2e.py, agent/tests | Process test and narrow workflow passed, including suspension after approval and frozen tenant before claim | Integration matrix |
| C1 | Unique schedules, restart, fencing, retry, cancellation, caps | src/agents/workflow, tests/agents_workflow.rs | DST units, concurrent claims, stale lease and cancellation passed | Integration matrix |
| C2 | Altered, rejected, expired or replayed consent never sends. Uncertain sends cannot retry | workflow/delivery.rs, tests/agents_workflow.rs and SMTP sink | Passed race, verification change, process kill after DATA and purge receipt tests | No external provider tested |
| C3 | Correlation, metrics, fail-closed settings, shutdown and disable | src/{runtime,metrics}.rs, scripts/agents-e2e.py | Invalid config rejected, graceful restart, disable and crash recovery passed | Hosted telemetry |
| D1 | Real provider adapter, bounded output, price and rate limits | agent/src/provider.ts, agent/tests/worker.test.mjs | Local simulated provider passed, no paid calls | Live model S1 |
| D2 | Strict portable runner and Worker bundle | pnpm --dir agent typecheck, lint, test, run dry-run | All passed, 14 tests including 13 workerd, 44.91 KiB / 11.61 KiB gzip | Hosted S1 |
| E1 | Two tenants, restart at approval, correction, daily unattended run and deletion | cargo build --locked --bin atom and python3 scripts/agents-e2e.py | Passed with real Rust process, disposable SQLite, Node fixture, scheduled workerd through loopback forwarding and SMTP sink | None locally |
| E2 | Rust formatting, Clippy, unit, DB boundary, vendored proto and v1 contracts | cargo fmt --check, cargo clippy --locked -- -D warnings, scripts/check-*.sh and scripts/test-v1-contracts.py | Formatting, boundary, proto and contracts passed including 12 contract tests, 470 non-DB unit tests and 25 API tests | Clippy passed before review, rerun in progress |
| E3 | Fresh DB per binary, upgrades, feature off, collections, AppSpec | .github/workflows/rust.yml and tests/agents_upgrade.rs | Targeted upgrade, agents, collection and AppSpec passed on PG18.7 and SQLite before review, as did SoftHSM recovery and PKI smoke | Post-review full matrix |
| E4 | UI, SDK, docs, OpenAPI and links | frontend.yml, sdk-ts.yml, Redocly and Mermaid parse | SDK 44 tests, builds, docs Worker typecheck, 68 static pages, 11 diagrams, 17 local guide destinations and 10 relative links passed. 138 UI tests and production build passed. Three existing OAuth redirect warnings | Passed |
| E5 | Concurrent bounded load and recovery | scripts/agents-e2e.py | See local measurements below | Hosted capacity |
| E6 | Regression coverage and independent review | .github/workflows/agents.yml and frontend.yml target feat/universal-backend | First review found runner isolation, delayed disclosure and cleanup gaps. Corrections applied | Focused re-review, hosted CI |
| S1 | Staging Worker, approved live model, sink, restart, source removal and rollback | [Staging procedure](../../../docs/content/docs/agents/operations.mdx#staging-smoke-test) | Unverified | No authorized deployment, secrets or sink |
| P1 | Production canary, capacity and rollback decision | [Operations](../../../docs/content/docs/agents/operations.mdx) | No deployment | S1 and documented operating limits |

## Local measurements

Linux x86-64 development host, concurrent compilation, unoptimized Rust, one persistent SQLite process and local file storage. One synthetic Markdown note, four parallel submissions in one tenant, restart, then four sequential Node 24 deterministic runner processes. Enqueue took 25, 36, 45 and 61 ms. All queued by 63 ms, restart took 225 ms, total 2.558 s including restart, 1.564 reports/s and zero failures. Separate race with four queued runs and two claimants yielded one lease. Cancellation and drain took 770 ms. This sample cannot size a deployed Worker or live model.

## Resume

Native work and checks recorded in tree `c25565f46c16c4e93ca93361e1b9c106e4817f91`. Runner added in tree `8eec3656433a4e48639d98c844e20a3654409ac4`. First integrated tree `e93f7601add37558ac271070935d49ffca098272`. Complete the database and lint gates, independent review and branch checks before staging. Preserve the verified trees and working changes. Never replay an interrupted send.

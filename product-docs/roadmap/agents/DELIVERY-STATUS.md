# Digest delivery evidence

[Plan and contracts](IMPLEMENTATION-PLAN.md) · baseline 13 December 2026. All gates below are local unless marked otherwise. Open gates block release.

| ID | Acceptance | Path or check | Status and result | Blocker |
|---|---|---|---|---|
| A0 | Verified strategy and plan | git write-tree, cmp | Strategy identical, planning checkpoint prepared | GPG pinentry failed |
| A1 | Opt-in definitions, edit, pause, history and UI | src/agents, ui | Pending | implementation |
| B1 | Authorized files, provenance, keyword and preferences | src/agents/knowledge | Pending | implementation |
| B2 | Vector enabled and absent | PostgreSQL and SQLite | Pending | qualification |
| B3 | Revocation, ceilings, tenant isolation, delete, injection and stale citations | scripts and Rust tests | Pending | implementation |
| C1 | Unique schedules, restart, racing leases, cancellation and budgets | src/agents/workflow | Pending | implementation |
| C2 | Exact consent, reject, expiry, replay, send and crash ambiguity | workflow and SMTP sink | Pending | implementation |
| C3 | IDs, metrics, bounds, disable and graceful stop | src/runtime.rs, src/metrics.rs | Pending | implementation |
| D1 | Real adapter, bounded provider errors and portable runner | agent | Pending | implementation |
| D2 | Typecheck, lint, Workers tests and dry-run | pnpm --dir agent | Pending | implementation |
| E1 | Two-tenant digest, restart, correction and daily wake | local E2E | Pending | implementation |
| E2 | Rust fmt, locked Clippy, unit, boundary and contract | bash scripts/check-v1-contracts.sh | Baseline contracts pass | integrated gates pending |
| E3 | CI DB suites, disabled, fresh and upgrade, collections and AppSpec | .github/workflows/rust.yml | Pending | disposable DBs |
| E4 | UI, SDK, docs, references, diagram and link checks | pnpm builds and tests | SDK baseline built | integrated gates pending |
| E5 | Throughput, latency, recovery and errors | local workload | Pending | measurement |
| E6 | CI coverage and independent review | workflows and full diff | Pending | integration |
| S1 | Staging Worker, approved live model, sink, restart and rollback | operations guide | Unverified | no authorized staging credentials |
| P1 | Production readiness and canary | capacity and pilot evidence | No deployment | staging and capacity gates |

Resume from the [delivery slices](IMPLEMENTATION-PLAN.md#baseline-and-delivery-slices) on this branch. Preserve the original strategy and any pending checkpoint files.

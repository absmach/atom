# Decisions · 13 December 2026

Read with [strategy](AGENT-BACKEND-STRATEGY.md) §§2–5, 8, 10–18. These choices govern the digest pilot. Record superseding evidence here.

| Status and choice | Reason and cost | Revisit |
|---|---|---|
| Adopt one repository and native Rust authority | Existing policy, PKI, API and transaction semantics survive. Full TypeScript rewrite risks parity and rollback. | Only with funded parity, migration tests and measured net savings. |
| Adopt portable TypeScript, optional Workers | One provider integration and two deploy targets introduce a service boundary and second build. Keep a local process if Worker CPU, latency or compatibility fails. | Compare engineering hours, cold and warm p95, retries, bundle and support. |
| Keep SQLite/Fly and PostgreSQL | One persistent process versus scaled writes. D1 would require reworking locks and transaction behavior. Mandatory hosted state complicates replay and export. | Reassess after tested consistency, backup, restoration and cost. |
| Adopt keyword and optional PostgreSQL vectors | Rank the authorized subset. Extra model or index complexity needs quality evidence. | Compare supported answers, leakage, latency and cost with vectors absent and present. |
| Adopt database jobs and one-use consent | Broker may be off and audit is best effort. Durable attempts and an action ledger cost writes. SMTP cannot atomically acknowledge a database transaction. | Consider FluxMQ fan-out after measuring polling and queue age. Keep uncertain sends fenced. |
| Defer selective WASM, Propeller and isolated sandboxes | Profile pure transforms first. Customer code requires independent identity, isolation, egress and teardown verification. | Only after measurable CPU pressure or a real execution use case. |
| Defer ontology, graphs, richer ingestion and Magistrala | Current need is text citations. More formats and device events add parsers, provenance and access checks. | Benchmark reviewed multi-hop questions or qualify concrete device workflows. |

**Economics.** Hypothetical monthly budget for 1,000 attempts and 900 useful reports, including retries. Assume $10 for model calls, $2 storage, $3 active execution, $6 idle capacity and $1 mail and monitoring. $22 / 900 gives $0.0244 per useful report. These are assumptions, independent of vendor quotes. Include origin round trips, waiting for inference, recovery and failed calls. Track acceptance separately from delivery. Reprice with invoices and check [Workers pricing](https://developers.cloudflare.com/workers/platform/pricing/) and [limits](https://developers.cloudflare.com/workers/platform/limits/) before deployment (strategy snapshot dated 13 December 2026). No pilot performance or usage is assumed.

## Implementation decisions

- Adopt a pinned, grant-free service credential and require live human sessions for owners. A global human selects a workspace subject to membership. This avoids replaying user credentials and denies scoped access tokens outright. Revisit for tenant-specific runner partitioning before widening trust.
- The v1 template fixes tools, preference scope and quotas in Rust. Only the configured model is persisted with the editable settings. Changing a definition supersedes its version and removes obsolete answers. This limits history to safe metadata for earlier versions. Revisit archival needs with a retention policy.
- Use ephemeral vectors over 16 English concept groups when enabled. This limits vocabulary and avoids a second provider or a stored embedding index. Revisit with a multilingual relevance benchmark. Private text and Markdown only.
- Keep the job and consent ledger internal. It commits atomically without extending the frozen v1 event catalog or relying on best-effort audit. Hard purge strips previews, keeps identifying IDs, digest and decision times, and fences possible sends as unknown. Revisit receipt retention before onboarding customers.
- Pin Mermaid's transitive DOMPurify to 3.5.0 because the existing docs high-severity audit failed on 3.4.12. Remove the override when the parent resolves a passing version.

## Review corrections

- Reserve the dedicated credential ID across all ordinary authentication paths even with the feature disabled. A grant-free service otherwise retains self-service operations. Use the canonical token verifier against a live row only on runner routes and reject any scoped ceiling. Revoke old tokens before changing the reservation. Revisit multi-origin trust with partitioned service identities.
- After a claim checkpoint, recheck the live lease and all sources. For history, collect rows before validating the full selection once per batch. An earlier permission decision must not survive a lock wait. The operator still trusts a runner that already received permitted text. Recheck access at the next boundary.
- Reject embedded NUL in user settings before PostgreSQL JSON conversion. Use fair scheduling so a persistently busy dispatch tick cannot indefinitely preempt cleanup.

## Release qualification

Local staging covers forced restart, pacing and bursts with intercepted model responses and disposable SMTP. The authorized hosted pilot uses an encrypted Fly volume and separate dashboard with public signup and dispatch off. Cloudflare runs a fixed adapter. There is no user code to execute, so a separate sandbox would add cost without a corresponding isolation requirement.

The pilot Worker has no public endpoint and no timer by default. An explicit verification window permits one model attempt for a selected run. The server increments the lease fence on each claim, so a retry cannot send that document again in verification mode. OpenRouter uses its own key and a fixed model with provider and price limits. Before customer enablement, measure real output, spend, recovery and sustained capacity, qualify mail with an isolated sink and define operational limits. Keep general scheduling separate from the closed pilot.

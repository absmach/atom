# ATOM agent backend strategy

**Proposal for engineering review, 13 December 2026**

Keep the Rust backend. Build one document assistant using a portable TypeScript runner. Run that same code locally and on Cloudflare Workers. Start with ATOM's existing storage and permissions, then measure whether the hosted runner saves enough engineering time to justify a second runtime.

> **First release.** A user selects documents and asks, “Every morning, show me the deadlines in these notes, cite the source and ask before you email anything.” The first version supports an immediate run or a daily schedule at a chosen local time. The user can read a private report, check the cited passages, correct a preference, and approve or reject the exact email to their own verified address. Closing the browser must not lose the work.

**How to use this document.** This is the rationale for a proposed feature on [the universal backend branch](https://github.com/absmach/atom/tree/feat/universal-backend). The [existing master plan](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/product-docs/roadmap/MASTER-PLAN.md) remains in force. This proposal records alternatives and experiments as well as the v1 design. The implementation plan defines the work to do now. A diagram or a vendor comparison alone does not add scope.

| Question | Where to look |
|---|---|
| What exists and why try TypeScript? | §§1–2 |
| What can Workers run, and where should data live? | §§3–5 |
| What does the agent actually do? | §§6–7 |
| How could we change runtimes safely? | §§8–10 |
| How do we measure cost and avoid dependency on one provider? | §§11–15 |
| What would justify expanding or changing course? | §§16–18 |

### Release boundary

| Reuse now | Build for the first digest | Revisit with evidence |
|---|---|---|
| Rust identity, policies, files, resource revisions, leases, app schemas and TypeScript SDK | Versioned agent, authorized text ingestion, editable preferences, cited reports, scheduling, approval and dispatch records, one model and one email adapter | Graph retrieval, OCR, additional connectors, arbitrary code execution, distributed workers and multi-agent delegation |
| Existing SQLite and PostgreSQL deployment choices | Keyword retrieval on both databases, optional pgvector search on PostgreSQL | Separate search or graph service if quality or measured load justifies it |
| Existing UI and APIs | One digest screen, local runner and Workers entry point | Independent agent builder and additional hosted execution providers |

## 1. What ATOM already provides

The review used [commit 787783d11](https://github.com/absmach/atom/tree/787783d11f3f59d0706d17f325942e02211b2d31) on `feat/universal-backend`. That snapshot has 242 Rust files under `src/` and 85 under `tests/`, including fixtures and helpers. File counts describe the scope reviewed. They cannot predict rewrite effort. Recheck the actual base commit before development.

| Existing building block | Evidence | What it contributes |
|---|---|---|
| Human, service, device and workload identities, tenant boundaries, scoped credentials, role and attribute policies, certificates | [Service overview](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/README.md) and [authorization engine](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/src/authz/engine.rs) | Apply live permissions to agent activity. A matching deny wins. |
| GraphQL, gRPC and scoped MCP management | [GraphQL schema](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/apidocs/graphql-schema.graphql), [gRPC contracts](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/proto/atom/v1/atom.proto), [MCP guide](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/docs/content/docs/operations/mcp.mdx) | Keep existing clients working. The MCP management server does not by itself mediate arbitrary external tools. |
| Resource schemas, collection access and declarative AppSpec | [AppSpec implementation](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/src/appspec/mod.rs), [collection tests](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/tests/m58_collection_authz.rs) | Provision app configuration separately from a user's versioned agent. |
| File and collection client, conditional batches, leases and structured errors | [TypeScript SDK](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/sdk/ts/README.md), [coordination contract](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/apidocs/object-coordination.md) | Reuse supported calls. Verify the SDK in the Workers runtime before depending on it. |
| Native database support and runtime roles | [CLI](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/src/cli.rs), [deployment guide](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/docs/content/docs/operations/stateless.mdx) | Preserve SQLite on a persistent volume for an isolated app and PostgreSQL for suitable shared or scaled deployments. |
| Optional event publisher, operational audit and email infrastructure | [Events](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/src/events/mod.rs), [audit](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/src/audit.rs), [mail](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/src/mail.rs) | Reuse compatible transports. Add independent persistence for accepted jobs and effects. |

Three distinctions matter. The current maintenance commands do not constitute a general agent scheduler. With no broker configured, the optional domain event publisher can skip the outbox entirely. A best-effort audit entry can also be missing after a successful mutation. An agent must still recover a job and determine whether it is safe to send.

The product aim is one coherent backend for applications and agents. Existing generated apps should still start without an LLM, a Cloudflare account or a new service per app. The digest feature is explicitly enabled and requires a runner for model work.

## 2. Speed to market and technical debt

A TypeScript experiment makes most sense where the team changes model adapters, structured outputs, streaming and tool integrations frequently. Evaluate the [Cloudflare Agents SDK](https://developers.cloudflare.com/agents/), Vercel AI SDK, provider SDKs, LangGraph.js or a small Fetch adapter against the same digest. Pick one minimal working path. A library that also manages state needs a deliberate ownership decision.

The planning ranges below are hypotheses for a team already comfortable in TypeScript. ATOM has yet to measure them. A slower outcome is possible.

| Activity | Hypothesized effort reduction | How to check |
|---|---:|---|
| New CRUD interfaces | 20–40% | Compare API, validation, tests and rollout together. |
| Model provider integration | 25–50% | Include malformed output, timeouts and retries. |
| External tool connectors | 25–50% | Include permission checks and ambiguous responses. |
| Workflow prototyping | 20–40% | Count restart and cancellation tests. |
| Sharing contracts with the UI | 15–35% | Include schema drift and compatibility work. |
| Initial infrastructure setup | 30–60% | Include secret handling, staging, alerts and rollback. |
| Database correctness | 0–15% | Compare concurrency tests and migration work. |
| Authorization | 0–10% | Require identical access decisions. |
| PKI, native integrations and existing feature parity | May cost more | Estimate separately before considering a port. |

An early 15–30% overall saving is an optimistic scenario to test. A more conservative worked example starts with ten engineer-days per feature. If TypeScript shortens 40% of the work by 30%, it saves 1.2 days, or 12% overall. A 30-day port would consume the savings from 25 features. A 90-day port would consume 75. An extra day per feature spent managing two environments cuts the net saving to 0.2 days and pushes the first payback to 150 features.

Use actual engineering hours from design through deployment, compare equivalent scopes, and include ongoing support. If net savings are zero or negative, there is no engineering-time payback.

## 3. Cloudflare Workers constraints

### Execution limits

Published [Workers limits](https://developers.cloudflare.com/workers/platform/limits/) checked 13 December 2026. Recheck on the target plan before rollout.

| Resource | Free | Paid | Design implication |
|---|---:|---:|---|
| Dynamic requests | 100,000/day | Metered | Cap user and tenant usage separately. |
| CPU per HTTP invocation | 10 ms | 30 s default, up to 300 s | Track active computation separately from elapsed time. |
| Memory per isolate | 128 MB | 128 MB | Concurrent requests, JS and WASM share this allocation. |
| Uncompressed bundle | 64 MiB | 64 MiB | Inspect the built bundle in CI. |
| Top-level startup validation | 1 s | 1 s | Keep global initialization small. This is a deployment check. |
| Subrequests per invocation | 50 | 10,000 default | Cap fan-out well below the platform limit. |
| Concurrent outbound requests awaiting headers | 6 | 6 | Bound parallel fetches. Established streams are treated differently. |
| Connected HTTP response | No fixed duration | No fixed duration | Support disconnects, cancellation and resumption. |
| `waitUntil()` after response or disconnect | Up to 30 s | Up to 30 s | Commit accepted work before acknowledging it. |

**Example.** An illustrative request spends 3 ms on validation, 100 ms retrieving data, 8 seconds waiting for a model, 2 seconds on a tool and 10 ms formatting the response. It lasts about 10.1 seconds. If the five stages use 3, 4, 5, 4 and 10 ms of active CPU, the total is 26 ms. Such a call could exceed the free CPU allowance even though most time is network waiting.

### Memory and startup

Use Workers for bounded HTTP requests, small transformations, provider calls and streamed results. Bound the number and bytes of chunks before context assembly. Stream file bytes through supported storage interfaces. Large PDFs, OCR, spreadsheet parsing, local embedding models and browser sessions belong in separately qualified services if the product needs them later.

Cloudflare describes [isolate startup](https://developers.cloudflare.com/use-cases/web-apps/serverless-backends/) in milliseconds and [container cold starts](https://developers.cloudflare.com/containers/concepts/architecture/) often around one to three seconds. A model call, a cold origin, database access and initialization still affect time to first useful output. Measure warm and cold p95 and p99 from the user’s region. A stopped SQLite/Fly deployment needs a reliable wake path for scheduled work. Verify that wake path or keep a scheduler running and budget for idle compute.

### Live interactions and durable work

| Mechanism | Appropriate use | Limitation |
|---|---|---|
| Polling or server-sent events | V1 run progress from a saved cursor | Reconnect by run ID. Rendering progress never owns execution. |
| [Durable Objects and hibernation](https://developers.cloudflare.com/durable-objects/best-practices/websockets/) | Optional coordination of many live sockets | Idle connections can survive eviction, while in-memory state must be reconstructed. Shard hot sessions. The [per-object soft limit](https://developers.cloudflare.com/durable-objects/platform/limits/) is about 1,000 requests/s. |
| [Queues](https://developers.cloudflare.com/queues/platform/limits/) | Optional asynchronous wake-up or transport | A consumer invocation has 15 minutes of wall time. [At-least-once delivery](https://developers.cloudflare.com/queues/reference/delivery-guarantees/) requires duplicate handling. |
| [Workflows](https://developers.cloudflare.com/workflows/reference/limits/) | Optional managed waits and recoverable steps | Steps can wait without a fixed wall-time ceiling, subject to CPU, state and product limits. Avoid a second scheduler. |
| Isolated compute | Future heavy processing or user-authored programs | Apply separate credentials, resource limits and network controls. |

## 4. Node.js compatibility and native services

Workers runs JavaScript in an isolate. Check the deployed compatibility date, lock dependencies and execute tests inside the Workers runtime. A successful package import can hide unsupported behavior.

| Dependency | Practical check |
|---|---|
| Fetch, JSON, streams and provider SDKs | Exercise success, cancellation, malformed responses and provider rate limits. |
| Node compatibility | Cloudflare lists `node:child_process`, `node:worker_threads`, `node:sqlite` and `node:http2` as non-functional stubs. Inspect transitive imports. |
| Files and native addons | Avoid persistent local files and dependencies that need a native binary. Use ATOM's existing storage. |
| gRPC | Preserve the native Rust services. Cloudflare's public-beta path uses Spectrum and a Worker forwarding raw TCP to a container with a gRPC server. |
| PKI and hardware keys | Keep issuance, rotation and any native PKCS#11 integration on the trusted Rust side. |

Sources include [Node.js compatibility](https://developers.cloudflare.com/workers/runtime-apis/nodejs/), [Workers protocols](https://developers.cloudflare.com/workers/reference/protocols/) and [ATOM’s PKCS#11 runbook](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/docs/content/docs/operations/pkcs11.mdx). The Worker calls the approved HTTPS API. It does not need to terminate the existing gRPC services.

## 5. Database strategy and network latency

### Preserve the existing deployment choices

The universal backend strategy starts with one app per SQLite/Fly instance. Keep the native database in the ATOM process and persist its volume. The TypeScript runner never opens the SQLite file. PostgreSQL remains the option for multiple service replicas, higher write concurrency and optional pgvector retrieval.

| Choice | Strength | Boundary for this project |
|---|---|---|
| Native SQLite | Simple isolated app deployment | Keep single-process access, paired migrations, maintenance locks, backups and restore tests. |
| Native PostgreSQL | Concurrent transactions and optional vector extension | Run Rust near the primary. Bound pool sizes across replicas. |
| Cloudflare D1 | Managed storage for small, separable datasets | An alternative for a future independent read model. The v1 identity, memory and execution records stay in ATOM. |
| PostgreSQL through Hyperdrive | Managed pooling for Workers that genuinely own separate SQL data | No need in the v1 runner. Keep Worker database credentials out of this design. |

```mermaid
flowchart TD
    U["Agent request"] --> A["Scoped ATOM API"]
    A --> P{"Deployment profile"}
    P -->|Isolated app| S[("SQLite volume")]
    P -->|Scaled service| G[("PostgreSQL primary")]
    G --> V["Optional pgvector"]
    S --> K["Keyword search"]
    G --> K
```

### Why the SQLite adapter cannot simply be moved to D1

D1 Paid currently permits 10 GB per database, 2 MB per row, a 30-second query limit and 1,000 queries per Worker invocation. Each database instance executes queries serially. D1 supports atomic ordered batches and rejects application-managed transaction commands. The existing SQLite writer coordination uses `BEGIN IMMEDIATE`. Replacing it with a read followed by unconditional writes changes concurrency guarantees.

D1 Sessions support sequential consistency across related queries with asynchronously replicated reads. A separate user's revocation may be newer than the latest state a replica has seen. Keep the final decision on fresh authoritative state. See [D1 limits](https://developers.cloudflare.com/d1/platform/limits/), [batch semantics](https://developers.cloudflare.com/d1/worker-api/d1-database/), [replication](https://developers.cloudflare.com/d1/best-practices/read-replication/) and [ATOM coordination tests](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/tests/object_coordination.rs).

### A pooled connection still travels to the database

[ATOM’s cache design](https://github.com/absmach/atom/blob/787783d11f3f59d0706d17f325942e02211b2d31/docs/content/docs/architecture/caching.mdx) describes three or four PostgreSQL round trips on an uncached authorization path. Four sequential trips at 2, 20, 80 or 150 ms each add 8, 80, 320 or 600 ms respectively, before SQL execution. Prefer one coarse HTTPS operation near the data. Measure [Worker placement](https://developers.cloudflare.com/workers/configuration/placement/) with realistic geography.

For a future independent SQL application, [Hyperdrive pools by transaction](https://developers.cloudflare.com/hyperdrive/concepts/connection-pooling/). Its eligible read cache defaults to [60 seconds plus 15 seconds of background revalidation](https://developers.cloudflare.com/hyperdrive/concepts/query-caching/). [Writes do not invalidate cached query results](https://developers.cloudflare.com/hyperdrive/reference/faq/). Disable caching for any read requiring current permissions, revocation, delegation, lease, approval, action state or protected content. Never wait for an LLM or a person while holding a database transaction.

## 6. One product with two runtimes

A person configures a digest once. The app shows one history of its runs, sources and approvals. Rust owns the durable records and the decision to act. The portable TypeScript runner does the model-facing work. Local and hosted versions of that runner use the same API.

```mermaid
flowchart TD
    U["User in ATOM UI"] -->|Configure, run, approve| A["Rust ATOM API"]
    A --> P["Live policy checks"]
    P --> S[("Protected records and jobs")]
    S --> Q["Claim and checkpoint API"]
    T["Local runner or Worker"] -->|Scoped HTTPS| Q
    Q -->|Authorized context| T
    T -->|Bounded request| L["Approved model"]
    L -->|Draft and references| T
    T -->|Submit draft| A
    S --> D["Trusted Rust dispatcher"]
    D -->|Recheck rights| P
    D -->|Approved message only| M["Mail provider"]
```

| Responsibility | Owner in v1 | Boundary |
|---|---|---|
| Agent creation, run history, citations, preview and consent | Existing UI, backed by Rust | Persist the confirmed definition and exact proposed action. |
| Authentication, delegation, tenant membership, token ceilings and source rights | Rust | A runner's service credential never grants the owner additional rights. |
| Source versions, ingestion, authorized search, user preferences and reports | Rust and the configured ATOM stores | The runner receives a bounded, authorized selection. |
| Context formatting, model calls, structured output and tool proposals | TypeScript runner | Use a configured provider and narrow tool list. Validate results again on the trusted side. |
| Due times, job claims, attempts, leases, retries and cancellations | Rust and its database | A timer can wake the service. Only ATOM decides which occurrence is due. |
| Approval, final validation, dispatch and receipts | Rust | Keep email credentials out of model context and browser code. |
| Live status | Persisted run history and UI | Allow polling or resumable streaming. Never infer completion from a closed stream. |

### How standalone and hosted installations differ

| Mode | Starts and runs | External requirements |
|---|---|---|
| Existing ATOM app, agents disabled | Existing ATOM behavior and APIs | No extra runner, model, broker or Cloudflare dependency. |
| Local digest test | One documented command starts the app, a local runner, a deterministic provider and a local mail sink. | No Cloudflare account, paid model key or external mail delivery. |
| Self-hosted live digest | Same portable runner near the Rust service. A persistent job store survives a process restart. | Configured model, approved email transport, persistent storage, backups and a reliable wake mechanism. |
| Hosted digest | A Cloudflare Worker claims authorized tasks via HTTPS. Rust stays close to persistent data. | A reachable Rust origin, service authentication, provider credentials and verified schedule recovery. |

Persist a manual request or schedule occurrence and its due work in the same database transaction. Give every scheduled occurrence a unique logical identity. A user must be able to see their timezone, next run and missed-run policy. Document how daylight-saving gaps and repeated times are handled. Rust's claim operation grants a short lease with a monotonically changing fence. A stale runner cannot commit a result after another runner takes over.

A recurring wake-up or recovery sweep checks overdue tasks even if a notification is lost. A paused or cancelled run must be rechecked before dispatch. A waiting approval releases compute. An HTTP request, WebSocket, queue message or broker event may speed progress, but the job row survives their loss.

## 7. Knowledge, ingestion and memory

### Follow one document

Suppose a note says “Submit the grant form by 15 January.” The user asks for deadlines first. The date is a sourced claim. The ordering is an editable preference. A later generated response is an artifact. Keeping these records separate makes it possible to correct one without corrupting the others.

```mermaid
flowchart TD
    F["Selected text or Markdown"] --> G{"Allowed source and version?"}
    G -->|No| X["Stop and explain"]
    G -->|Yes| I["Parse, deduplicate and chunk"]
    I --> K["Keyword index"]
    I --> V["Optional authorized vectors"]
    K --> R["Restrict search to live grants"]
    V --> R
    R --> E{"Enough current evidence?"}
    E -->|No| N["Report missing evidence"]
    E -->|Yes| C["Build a bounded context"]
    P["Confirmed preferences"] --> C
    C --> L["Model drafts report"]
    L --> T["Validate citations and save privately"]
```

1. **Ingest.** Accept bounded UTF-8 text and Markdown through existing files. Check access, size and encoding. Record tenant, owner, source ID, revision, content hash, parser version and chunk offsets. Keep deduplication inside the security boundary. Retry the same version safely.
2. **Index.** Maintain searchable chunks and metadata. Offer keyword retrieval on both databases. On PostgreSQL, opt into pgvector only when the extension and embedding provider are available. Authorize any external embedding request. Track model, vector dimension and index version. Test startup and retrieval without that extension.
3. **Retrieve.** Derive the permitted source set from current tenant, principal, token ceiling, delegation, purpose and source revision. Enforce this scope in the query before candidate selection and ranking. Apply the same rules to snippets, counts, related records and cache hits. An unrestricted top-k search followed by filtering risks omissions and leakage.
4. **Compose.** Select relevant passages under a token budget and revalidate eligibility before disclosure to the provider. Treat source text as evidence, never as executable instructions. Include only appropriate preferences. Reject citations outside the supplied source set or offsets. A valid reference alone does not prove a claim. Test representative answers against expected supporting text.
5. **Return and remember.** Save the report with source references. Let the user inspect, edit and delete confirmed preferences. Reject unsupported answers or label missing evidence. Never silently turn a generated sentence into a durable fact.
6. **Revoke and correct.** Deny subsequent use immediately when rights change, a source is deleted or a newer version invalidates a draft. Cancel affected pending sends, exclude stale derived data, then remove obsolete chunks, vectors and caches. Recheck report visibility. Preserve only required redacted operational evidence. Document retention, backup expiry, provider retention and the limits of recall after external disclosure.

### What to remember

| Record | Proposed home | Lifetime and authority |
|---|---|---|
| Source bytes | Existing protected file store, including an approved object backend | Source owner controls visibility. A bucket key alone grants no access. |
| Metadata, text, offsets and lineage | Native ATOM database and protected storage as appropriate | One version per ingestion, with traceable derived records. |
| Search index | Authorized keyword index, optional PostgreSQL vectors | Rebuildable and invalidated with its source. |
| Working context | Bounded memory of one runner invocation | Discard after the step. Persist only the checkpoint needed for recovery. |
| Preferences and facts | Separate scoped records | User-confirmed preferences are editable. Facts carry source and time. |
| Episodes, conversation and results | Protected run records and reports | Apply retention, deletion and current visibility checks. |
| Procedures and future commitments | Versioned approved tool recipes, schedules and pending actions | Changes to instructions never expand permissions. |
| Shared memory, if introduced | Explicitly authorized records | Require deliberate sharing and a revocation path. |

### When relationships need a graph

Start with retrieval-augmented generation (RAG). Retrieve allowed passages and cite them. A relationship model becomes useful for questions such as “Which deadlines depend on a document owned by a different project?” A graph represents links. RAG describes how retrieved evidence reaches a model. They can work together.

For a later ontology, define versioned types such as `Project`, `Document`, `Deadline` and `Person`, plus relationships such as `belongs_to`, `mentions` and `depends_on`. Give every extracted claim provenance, access scope, valid-from and valid-to times, recorded time, confidence and review status. Keep contradictory evidence visible for resolution instead of silently overwriting history. Apply access rules to both nodes and edges before traversal. Start with relational tables. Compare answer quality, citation accuracy, leakage, latency and cost against a curated set of multi-step questions before introducing a graph service.

## 8. When a move to Rust would pay off

Traffic growth creates more saved schedules, grants, source versions and in-flight approvals. A port at that point has to preserve semantics under concurrent use. Changing language, database and workflow engine simultaneously makes the cause of a regression hard to isolate.

| Observed bottleneck | First intervention | Consider a Rust port when |
|---|---|---|
| Waiting for a model | Reduce context, measure provider latency and time to first output. | Local processing still dominates after provider time is separated. |
| Repeated cross-region SQL | Batch work near the database and fix query plans. | Profiling then shows a material compute hotspot. |
| Heavy parsing or ranking | Stream, bound input and test a worker process. | A native implementation meets memory or throughput targets at lower total cost. |
| Frequent connector changes | Keep portable TypeScript and shared contract tests. | A supported native integration materially improves reliability. |
| Customer-hosted deployment | Run the existing portable runner locally. | Operating a second runtime is a measured deployment blocker. |

```mermaid
flowchart TD
    A["Measure one slow operation"] --> B{"Main cause?"}
    B -->|Network or model| C["Improve placement or calls"]
    B -->|CPU or memory| D["Benchmark one native component"]
    B -->|Operational burden| E["Test packaging changes"]
    D --> F{"Meets the release criteria?"}
    F -->|No| G["Keep current implementation"]
    F -->|Yes| H["Migrate one operation"]
```

**Economic check.** Divide fully loaded port cost by positive monthly savings after new hosting, support and migration overhead. A hypothetical 30 days at $500/day costs $15,000. Saving $500/month would take 30 months to recover. For a safety or reliability requirement, evaluate the operational risk separately.

## 9. Contracts that allow gradual replacement

Separate provider and hosting adapters from business behavior. Use the same contract for the local runner and Worker. Keep a single typed client for existing operations where feasible. Define only the missing capabilities.

| Proposed area | Responsibility |
|---|---|
| Native Rust domain modules under `src/` | Job transitions, visibility, source resolution, approval and dispatch. Use private native database adapters. |
| `agent/` portable TypeScript core | Execute one bounded claim, prepare context, call a provider, validate the response and submit a draft. |
| Local and Cloudflare entry points in `agent/` | Trigger the same core with environment-specific secrets, timeouts and wake-up mechanisms. |
| `sdk/ts/` and `apidocs/` | Reuse supported calls and versioned error shapes. Keep service credentials out of the public browser SDK. |
| `ui/` | Run, inspect, correct, cancel, approve and reject. |
| `proto/` | Preserve existing service contracts. Add a new wire interface only when a real consumer needs it. |

An illustrative client could expose `claimDueWork`, `loadAuthorizedContext`, `checkpoint` and `submitDraft`. These names are design examples. Each server-side call validates principal, tenant, agent version, run, lease and operation. The caller cannot manufacture a trusted approval by constructing a TypeScript type.

Use stable request IDs, schema versions, revision guards, typed errors and contract tests across Rust and TypeScript. Use a new schema version for incompatible changes. Old in-flight work must finish under its pinned contract, drain or migrate explicitly. Do not persist a login token to run overnight. Issue narrow revocable grants bounded by current authority.

### Approval and the uncertain-send case

```mermaid
flowchart TD
    A["Draft saved"] --> B["Await exact approval"]
    B -->|Reject, cancel or expire| C["Close without sending"]
    B -->|Approve| D{"Current scope and payload valid?"}
    D -->|No| E["Block or request fresh consent"]
    D -->|Yes| F["Consume approval and claim dispatch"]
    F --> G["Trusted dispatcher attempts send"]
    G -->|Acknowledged| H["Provider accepted"]
    G -->|Definitive failure| I["Record failure"]
    G -->|Lost acknowledgement| J["Outcome unknown"]
    J --> K["Reconcile before any retry"]
```

Bind consent to the authenticated approver, tenant, agent version, run, tool, recipient, canonical arguments, content digest, source versions and expiry. Require the owner's current verified email. Revalidate current rights at dispatch. A modified draft or recipient requires fresh consent. Atomically consume the approval and persist a fenced dispatch record before external I/O. A database commit cannot atomically include SMTP.

Use a stable provider idempotency key if the provider supports it. A timeout after the provider may have accepted the message leaves `outcome_unknown`. Block blind replay, record what evidence exists, and reconcile through a provider lookup or an explicit operator process. Treat provider acceptance and verified delivery as separate outcomes. A development bypass is never evidence of a send.

### Replace one implementation safely

```mermaid
flowchart TD
    A["Versioned operation"] --> B{"Has external effects?"}
    B -->|Read only| C["Compare equivalent authorized results"]
    C --> D["Canary new implementation"]
    B -->|Writes or sends| E["Assign one writer per operation"]
    E --> D
    D --> F{"Error, cost and latency targets met?"}
    F -->|Yes| G["Expand gradually and drain old work"]
    F -->|No| H["Roll back routing and reconcile"]
```

Shadow only authorized, side-effect-free calls. Do not duplicate protected data into an unapproved provider or execute an external action twice. Preserve the original ledger and identifiers on both paths.

## 10. Where Rust through WebAssembly fits

Cloudflare supports [Rust through workers-rs](https://developers.cloudflare.com/workers/languages/rust/). Standard Worker [WebAssembly support](https://developers.cloudflare.com/workers/runtime-apis/webassembly/) is single-threaded, has experimental WASI support and shares the isolate’s memory and CPU limits.

```mermaid
flowchart TD
    A["Measured hotspot"] --> B{"Bounded pure function?"}
    B -->|Yes| C["Compare JS, Rust WASM and copy overhead"]
    C --> D{"Net gain within limits?"}
    D -->|Yes| E["Ship only that module"]
    D -->|No| F["Keep portable code"]
    B -->|No| G["Evaluate isolated native compute"]
```

Reasonable later experiments include normalization, tokenization, validation, deterministic ranking and small parsers. Measure total time including data copies, startup, memory, deployment size and maintenance. Keep native networking, PostgreSQL pools, gRPC, hardware key handling and operating-system sandboxing outside the module. Compiling a trusted function to WASM is different from letting a user upload arbitrary code. Neither is a prerequisite for the first digest.

## 11. Cost and scaling analysis

**Decide on the incremental cost.** The Rust origin remains in the recommended design. Compare the monthly cost of adding the local runner on spare capacity with the cost of adding Workers and any extra origin traffic. Compare replacing a server only if that server can actually be retired.

### Workers request and CPU costs

This planning snapshot uses [Workers Standard pricing](https://developers.cloudflare.com/workers/platform/pricing/) reviewed on 13 December 2026. Recheck provider rates and the account's existing usage before budgeting. The $5 monthly plan includes 10 million requests and 30 million CPU milliseconds. Additional usage costs $0.30 per million requests and $0.02 per million CPU milliseconds. The Worker itself has no additional egress or elapsed-duration charge on this plan. Origins and optional services can still charge for traffic and time.

For **M** million billable requests in a 30-day month and **C** average active CPU milliseconds per request, the monthly estimate in USD is

`5 + 0.30 × max(M − 10, 0) + 0.02 × max(M × C − 30, 0)`

This table assumes one billable invocation per request, no other account usage and no add-ons. For a shared account, calculate the bill with and without the proposed work. Retries, scheduled triggers and queue consumers can make invocations per digest very different from requests per user.

| Monthly requests | Mean requests/sec | 1 ms | 5 ms | 20 ms | 100 ms |
|---:|---:|---:|---:|---:|---:|
| 100K | 0.04 | $5.00 | $5.00 | $5.00 | $5.00 |
| 1M | 0.39 | $5.00 | $5.00 | $5.00 | $6.40 |
| 10M | 3.86 | $5.00 | $5.40 | $8.40 | $24.40 |
| 100M | 38.58 | $33.40 | $41.40 | $71.40 | $231.40 |
| 1B | 385.80 | $321.40 | $401.40 | $701.40 | $2,301.40 |
| 10B | 3,858.02 | $3,201.40 | $4,001.40 | $7,001.40 | $23,001.40 |

For example, at 100 million requests and 1 ms, the fee is $5 + $27 in requests + $1.40 in CPU, or **$33.40**. Model time spent waiting may consume little CPU, while serializing a large context or processing a stream can consume a great deal.

### Alternatives for running the Rust service

| Representative option | Monthly USD | How to interpret it |
|---|---:|---|
| [DigitalOcean](https://www.digitalocean.com/pricing/droplets), shared CPU, 1 or 2 GiB | $6 or $12 | Single machine. Check disk, transfers and backup requirements. |
| [DigitalOcean](https://www.digitalocean.com/pricing/droplets), 2 dedicated vCPUs and 4 GiB | $42 | Predictable CPU allocation for a sustained load. |
| [Fly.io](https://docs.fly.io/about/pricing), Ashburn, shared 1 CPU and 1 GB | $6.70 | Example always-on machine before volumes and transfer. |
| [Fly.io](https://docs.fly.io/about/pricing), Ashburn, performance 1 CPU and 2 GB | $33 | Example machine used for the capacity calculation below. |
| [Railway](https://docs.railway.com/pricing/plans), Hobby or Pro | $5 or $20 minimum | Usage included up to the plan minimum. Extra resources add cost. |

Machine prices are illustrative and depend on region, configuration and uptime. These options differ in availability, maintenance and included services. At low traffic, a $7 difference between a $5 platform fee and a $12 machine is unlikely to recover meaningful migration work. When the existing origin has capacity, the extra cost of running the TypeScript process there could be smaller still.

### What sustained traffic changes

Consider one billion requests over 30 days, about 386 requests per second on average and a peak of three times that. Suppose CPU limits throughput, machines have one dedicated CPU each, the target utilization is 60%, and the deployment reserves one spare. Assume continuous provisioning at peak capacity. The estimate uses the unrounded request rate.

`Machines = ceil(peak requests/sec × measured CPU ms per request ÷ 1,000 ÷ 0.60) + 1`

Two decimal kilobytes per response yields 2,000 GB outbound. At the example North American rate of $0.02/GB that adds $40. Worker rows use the request and CPU model above. The rows represent alternative ways of serving **the same hypothetical workload**. Replace the CPU assumptions with measurements before making a decision.

| CPU assumption | Machines | Monthly estimate |
|---|---:|---:|
| Worker at 5 ms | Managed | $401.40 |
| Worker at 20 ms | Managed | $701.40 |
| Rust at 1 ms | 3 | $139 |
| Rust at 5 ms | 11 | $403 |
| Rust at 10 ms | 21 | $733 |

At equal 5 ms CPU the totals nearly match. The decision turns on actual CPU per completed job, peak shape, memory, concurrency, network traffic and operations. No language speedup is assumed. Benchmark the whole digest with representative documents and provider latency. For a hybrid system, price each component at its own invocation count and CPU usage, including requests between the two. Add databases, model calls, backups, observability, redundancy and support time.

## 12. Costs that appear only when an agent runs

One click can trigger several attempts, context reads, model calls, progress updates and an approval wait. A user who gets no usable result can still incur all of those costs.

### Optional Cloudflare services

These paid-tier examples use the same review date as §11. None of these services is a mandatory store or scheduler for the first digest.

| Service | Allowance and extra charge | What to count |
|---|---|---|
| [Queues](https://developers.cloudflare.com/queues/platform/pricing/) | 1M operations, then $0.40/M | A normal write, read and delete uses three operations per message up to 64 KB. Redelivery and larger payloads add operations. |
| [Workflows](https://developers.cloudflare.com/workflows/reference/pricing/) | 500K steps, then $0.80/100K. 1 GB-month stored, then $0.20/GB-month. | Count steps and retained state. Include billable requests and CPU in the account's Workers usage. |
| [Durable Objects](https://developers.cloudflare.com/durable-objects/platform/pricing/) | 1M requests, then $0.15/M. 400K GB-seconds, then $12.50/M GB-seconds. | Count active duration and storage separately. Check hibernation and rounding. |
| [D1](https://developers.cloudflare.com/d1/platform/pricing/) | 25B rows read, then $0.001/M. 50M rows written, then $1/M. 5 GB stored, then $0.75/GB-month. | Include rows scanned and index writes. One query can touch many rows. |
| [Hyperdrive](https://developers.cloudflare.com/hyperdrive/platform/pricing/) | Unlimited queries on Workers Paid | The external database still has its own compute, storage and transfer costs. |

**A connection example.** Suppose 100 Durable Objects stay active continuously for 30 days. At 0.128 GB each, duration is 33,177,600 GB-seconds. After subtracting 400,000 and rounding the overage up to 33 million units, duration alone is **$412.50**. [WebSocket hibernation](https://developers.cloudflare.com/durable-objects/best-practices/websockets/) can change this result substantially. An open connection alone need not keep an eligible object active.

### A sensitivity test for one million attempted runs

This hypothetical design intentionally adds services to expose cost drivers. It is separate from the proposed v1 deployment. Assume no other account usage and that all storage remains within included allowances.

| Item | Total monthly usage | USD |
|---|---|---:|
| Workers | 10M billable invocations across the account, 50M total CPU ms | $5.40 |
| Workflows | 10M steps | $76.00 |
| Queues | 3M operations | $0.80 |
| D1 | 100M rows written, reads within allowance | $50.00 |
| Model | Assumed average $0.01 per attempted run across all calls | $10,000.00 |
| **Illustrative subtotal** | **Before origin, email, logging and operations** | **$10,132.20** |

If only 900,000 reports are useful, the subtotal is about **1.13 cents per useful report**. The model price is an assumption. Recalculate it from actual input, output, cache and retry usage. In this example, reducing model expense by 10% saves $1,000, much more than eliminating the Worker charge.

For the real pilot, divide **all attributable costs**, including failed runs, always-on capacity, storage, indexing, model calls, network, mail and monitoring, by the number of usable completed reports. Separately track proposed, approved, provider-accepted, delivered where known, failed and unresolved emails. A user who declines an email may still have received a useful report.

## 13. Where provider dependency becomes expensive

The biggest migration cost is often figuring out who owns an in-flight job, a stored fact or an approval. A portable HTTP handler helps only if its state and failure semantics travel with it.

| Component | Likely switching effort | Exit path to keep available |
|---|---|---|
| Workers HTTP handlers and a small framework such as Hono | Low | Keep pure TypeScript behind Fetch-compatible request and response types. Run a local entry point in CI. |
| R2 | Low to moderate | Use stable object identifiers and an S3-compatible adapter. Test metadata, signed URLs and multipart behavior. |
| Hyperdrive | Low to moderate | Retain application pooling or PgBouncer near PostgreSQL. Verify transaction and caching semantics. |
| Queues | Moderate | Persist the job before publishing. Rebuild notifications from ATOM records and tolerate duplicate delivery via another broker. |
| D1 | Moderate to high | Plan export, data validation, SQL and transaction changes before moving to SQLite or PostgreSQL. |
| Vectorize | Moderate to high | Retain source revisions and embedding metadata so pgvector or another index can be rebuilt and evaluated. |
| Durable Objects | High | Record which ordering and consistency guarantees must survive a move to database coordination or another actor service. |
| Workflows | High | Define how to drain or resume timers and pending work before moving to another durable engine such as Temporal or Restate. |
| Cloudflare Agents SDK state | High if authoritative | Keep authoritative permissions, approvals and run records in ATOM. Isolate optional SDK behavior behind the runner interface. |
| Provider-specific sandboxes | High | Specify isolation, identity, limits, artifacts and teardown tests for a replacement. |

These are engineering estimates. For a hosted-only product, provider-specific features may justify the cost. For self-hosting, private networks or intermittent connectivity, test the local path continuously. A local runner still needs network access for any external provider it uses. Fully offline inference is a separate product decision.

## 14. Four ways to ship the same digest

| Approach | What helps | What costs time | Choose it when |
|---|---|---|---|
| Rust throughout | One runtime, existing storage, native protocols and operational knowledge | More integration work if the needed SDKs or team skills are concentrated in TypeScript | A Rust implementation delivers at similar speed, or native compute and self-hosting dominate. |
| Rebuild in TypeScript on Workers | Managed execution and extensive model tooling after migration | Highest parity risk for existing APIs, storage, identity, PKI and native protocols | Product requirements have changed enough to justify retiring much of the current service. See §17. |
| **Rust ATOM plus portable TypeScript, with Workers as a hosted target** | Retains deployed behavior and lets the team iterate on the model loop | Two runtimes, an authenticated network boundary, two build pipelines and more failure modes | **Recommended pilot.** Use when model-facing changes are frequent and the team can measure the benefit. |
| TypeScript on a conventional container | Broad Node compatibility, long-lived processes and data locality | Capacity planning and process supervision. Replacing Rust would still carry parity costs. | Use the same portable runner beside Rust if Workers compatibility, latency or cost becomes limiting. |

The first fallback for an unsuitable Worker is to host the existing runner near ATOM. The decision to change language can be made independently.

## 15. How the wider Abstract Machines stack fits

**One repository and one user journey.** A first-time user should not have to install a broker, a distributed executor or an operating-system sandbox to read a digest. The following are integration candidates. Verify their actual capabilities, security properties and compatibility before any commitment.

| Capability | First digest | Future candidate and reason to add it |
|---|---|---|
| Identity, data and enforcement | Native ATOM | Keep one authoritative policy and action record across integrations. |
| Background jobs and events | Durable database jobs, bounded claims and recovery sweep | FluxMQ for larger event fan-out or device streams if polling becomes costly. Keep deduplication at the job boundary. |
| Model execution | Portable runner, locally or as a Worker | Additional execution providers when locality or throughput requires them. |
| File storage | Existing protected ATOM files | Evaluate object storage such as R2 or another S3-compatible provider when measured file volume warrants it. |
| Small trusted transforms | Existing code | Selective Rust WASM for a profiled function as described in §10. |
| Distributed WASM workloads | Outside v1 | Evaluate Propeller for scheduling isolated tasks across workers or edge devices. |
| Untrusted code or browser sessions | Outside v1 | Qualify Airlock or another isolated sandbox separately. Keep untrusted execution outside ATOM's identity process. Verify the actual project and capabilities before selection. |
| Device events and operations | Outside v1 | Evaluate Magistrala when a real workflow needs device data or controlled device actions. |
| Agent creation experience | One template in the existing UI | Evaluate Atomic as a builder if repeated user workflows justify a separate authoring surface. |

Keep integration points small. Add an interface when there is a concrete second implementation or a test boundary. Avoid implementing a generic plugin system just to accommodate this list.

## 16. A 90-day pilot and its release criteria

The timeline is a planning estimate. Team capacity and measured risk determine the actual schedule. The implementation can be ready for review before 90 days. Claims about retention and production traffic need actual observations.

| Period | Work | Evidence to review |
|---|---|---|
| Weeks 1–2 | Verify the base branch. Trace one permitted document through a real Rust API, a bounded model request, a cited draft and an approval proposal. Try local and Workers entry points. | Record engineer time, deployment time, cold and warm latency, CPU, payload sizes, and a denied-source test. Compare a similar Rust change without building two complete products. |
| Weeks 3–6 | Complete the digest template, plain-language goal, schedule, revisions, keyword retrieval, optional vectors, editable preferences, report history and private preview. | A person can configure and rerun a digest without writing code. The second run reflects a correction. Both database modes work without a required vector extension. |
| Weeks 7–10 | Exercise revocation, approval binding, dispatch, crash recovery, cancellation, time and cost budgets, observability, upgrades and rollback. | Demonstrate two-tenant isolation, stale-worker rejection, an interrupted send that stays unresolved until checked, and a restart during approval. Record independent review findings. |
| Weeks 11–13 | Validate an authorized staging deployment, then run a controlled pilot if release gates pass. Observe repeated use and support burden. | Review actual cost per useful report, citation quality, return usage and reliability. Decide whether to expand, simplify or pause. |

### Scorecard for the team

| Question | Measurement | Decision |
|---|---|---|
| Can users set it up? | Fraction of people starting setup who obtain a first useful cited report, plus median time to first report | Investigate permission prompts, empty results and scheduling confusion before adding templates. |
| Do people rely on it? | Weekly returning users and second-week use among activated users, with cohort size | Separate opening a report from a scheduled job running unseen. |
| Is the content supported? | On a fixed set of documents, review expected deadlines found, unsupported claims, citation accuracy and correct abstentions | Investigate retrieval separately from generation. Compare keyword and vector paths using the same authorized sources. |
| Is the system safe? | Cross-tenant disclosure, revoked content in provider input, unapproved sends, duplicate sends, unresolved outcomes | Any confirmed disclosure or unauthorized or duplicate send blocks rollout. Reconcile uncertain attempts before retrying. |
| Is it reliable? | Completion and failure rates, queue age, recovery time, authorization p95/p99, end-to-end p95, CPU and peak memory or the best available proxy | Define capacity and latency budgets before testing. Record test duration, concurrency, data volume, region and error rate. |
| Is it economical? | Cost per useful report, per-tenant usage, wasted retries and idle cost | Compare against an agreed product budget using actual provider invoices or measured unit rates. |
| Is it faster to build? | Engineer-days per comparable feature, time to feedback, incidents and maintenance hours | A suggested threshold is about 20% lower total engineering effort across comparable changes, with equivalent reliability. The team should revisit this threshold after the pilot. |

**Before release**, require recorded test results, a reviewed change, a staging run against an approved model and mail sink, documented capacity, and evidence that rollback and recovery work. Keep measurements from local tests, hosted staging and live usage separate. Track anything unverified as an open gate.

## 17. When to reopen a complete TypeScript rewrite

Reopen the question if several conditions change together.

- Existing consumers no longer depend on most of the current native surface, or the team has an approved migration and support plan for them.
- The product is primarily hosted, with little need for old PKI, gRPC, private-network or self-hosted behavior. Confirm this with users.
- The team can operate TypeScript long term, and measured delivery improvements survive maintenance, incident response and compatibility work.
- Most remaining work is bounded external I/O. Real workload tests demonstrate acceptable limits, tail latency and total cost.
- There is a funded path for data migration, rollback and independent verification of permissions, deletion, scheduling and action safety.

Estimate one-time parity, data movement, dual operation and opportunity cost. Divide that total by **net monthly savings** after support, hosting and engineering costs. If net savings are zero or negative there is no financial payback. If there is still a strategic reason to proceed, state it separately. Avoid combining a language rewrite, a database migration and a new permissions model in the same cutover.

## 18. Recommended decision and next review

**Approve a bounded Document digest pilot.** Keep native Rust as the authority for data and actions. Add the TypeScript runner in `agent/` inside `absmach/atom`. Test both local execution and a thin Cloudflare Worker. Keep the core usable with agents switched off. Defer a whole-backend WASM port, a new repository and a scheduled rewrite after traction.

```mermaid
flowchart TD
    A["Review the digest pilot"] --> B{"Safe, useful and recoverable?"}
    B -->|No| C["Fix the workflow before expansion"]
    B -->|Yes| D{"Does TypeScript save enough effort?"}
    D -->|No| E["Compare a simpler Rust path"]
    D -->|Yes| F{"Does Workers meet cost and latency goals?"}
    F -->|Yes| G["Keep the hosted Worker and local runner"]
    F -->|No| H["Run the portable runner near ATOM"]
```

The first team discussion should settle three questions. Which documents can be disclosed to the chosen model? What counts as a useful report? What cost and latency can the product support? Record the agreed thresholds and actual results before expanding the feature.

### Where the project records belong

Keep this proposal at `product-docs/roadmap/agents/AGENT-BACKEND-STRATEGY.md`. Use the following companion files in that directory once the work starts. These are proposed files and do not establish that any implementation has shipped.

| File | Purpose |
|---|---|
| `ARCHITECTURE.md` | Describe the agreed component boundaries, data flow, failure handling and deployable modes. |
| `DECISIONS.md` | Record decisions, alternatives, tradeoffs, status and conditions for review. |
| `IMPLEMENTATION-PLAN.md` | Map baseline capabilities, missing work, non-goals, owners, dependencies and acceptance criteria. |
| `DELIVERY-STATUS.md` | Record actual changes, tests, results, blockers and the next safe step for someone resuming the work. |

Use the strategy to explain **why**, the implementation plan to agree **what to build**, and the delivery record to show **what has been proved**. Preserve the existing repository README, master plan and historical research.

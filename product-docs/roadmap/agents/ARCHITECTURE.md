# Document digest architecture

Implemented locally for v1, strategy §§3–7 and 9–10. The [evidence table](DELIVERY-STATUS.md) tracks implementation. The closed pilot hosts Rust and the dashboard on separate Fly Machines and the private polling adapter on Cloudflare. Customer rollout remains gated. Existing Rust handles identity, online authorization, files and SMTP. Runtime definitions, work and consent belong to the origin. The [contract](IMPLEMENTATION-PLAN.md#shared-v1-contract) fixes the boundary.

```mermaid
flowchart LR
  U["Browser · untrusted input"] -->|session| R
  subgraph Origin["Trusted native Rust"]
    R["Tenant + owner + live PDP"] --> DB[("Definitions, runs, approvals")]
    R --> F[("Private files and chunks")]
    S["Schedule and recovery sweep"] --> DB
    S --> D["Dispatcher · SMTP secrets"]
  end
  W["Local runner or Worker · service token"] -->|HTTPS claim and submit| R
  W -->|bounded data and model key| M["Approved model"]
  D -->|recheck then send| P["SMTP"]
```

A single SQLite process on a persistent Fly volume needs an awake scheduler or reliable wake path. Hosted PostgreSQL supports multiple native processes near the primary. The Worker timer only polls. For OpenRouter the Worker passes bounded chunks and structured instructions to the fixed chat endpoint. The origin retains all tools, session credentials and dispatch authority. A pilot timer requires a specific run and expiry. Rust selects the run before retrieving context. Under the tenant lock it rechecks that the attempt count and fence are zero. Only the first lease can reach the provider. Local and hosted runners share one contract. Existing apps run with agents off. With agents on, Rust can manage definitions, queue, display and decide without a model process. Progress on drafts needs a runner. Broker, vectors and Cloudflare are optional.

```mermaid
flowchart TD
  F["Private UTF-8 file"] --> A{"Current tenant, delegated IDs and read grant?"}
  A -->|No| X["Deny and invalidate"]
  A -->|Yes| I["Hash, deduplicate, record revision and byte ranges"]
  I --> K["Rank allowed chunks only"]
  K --> C["Recheck before disclosure"]
  C --> M["Bounded model with separate explicit preference"]
  M --> V{"Current lease and exact citations?"}
  V -->|No| X
  V -->|Yes| H["Private report · check again on every read"]
```

Do not promote model text to memory. Persist only user-confirmed preferences. Revoke via pause, change, permission removal or file deletion. Invalidate access first and sweep stale copies. Restrict database backups and set expiry before rollout. Provider retention and already accepted mail lie outside local erasure.

```mermaid
flowchart TD
  W["Saved canonical preview"] --> A{"Owner decision"}
  A -->|Reject| R["Rejected"]
  A -->|Timeout| E["Expired"]
  A -->|Cancel| C["Cancelled"]
  A -->|Approve exact digest| G["Approved"]
  G -->|Cancel before claim| C
  G --> V{"Rights, versions, expiry and recipient still match?"}
  V -->|No| B["Block"]
  V -->|Yes| D["Consume once and persist dispatching"]
  D -->|Acknowledged| P["Accepted by provider"]
  D -->|Definite error| F["Failed"]
  D -->|Timeout or crash| U["Outcome unknown"]
  U --> O["Operator reconciles against provider before any new send"]
```

No transaction spans human or network waits. Fence old claims, retry model work within limits and keep uncertain sends out of automatic retries. Retain redacted operational evidence for reconciliation. Limit retention of reports and backup copies per deployment policy.

## Implementation and retention

The session creates an owner and tenant scoped definition. Its active version is the revocable delegation. The dedicated global service token has no ordinary grants and can only request work through the runner interface. The native poller checks daily occurrences, leases and actions every two seconds. A work claim sends authorized excerpts to a trusted runner. Revocation cannot recall an excerpt already disclosed. Rust checks all selected sources, including those omitted by ranking, before accepting output or revealing it again. A private report can complete without email when verification is absent.

Checks on reads do not wait for maintenance. Every minute the chunk sweep visits up to 16 source keys. Completed reports come up for revalidation in bounded batches with a five-minute interval between checks. Backlog can extend cleanup time. The origin removes invalid text and previews, preserves redacted consent metadata across hard purge and retains live reports until invalidation. No general report TTL runs. The operator reconciles an unknown outcome outside the workflow. Only a new proposal with fresh consent can authorize another send after confirmed non-acceptance.

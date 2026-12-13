# Document digest architecture

Design for v1, strategy §§3–7 and 9–10. The [evidence table](DELIVERY-STATUS.md) tracks implementation. Existing Rust handles identity, online authorization, files and SMTP. Runtime definitions, work and consent belong to the origin. The [contract](IMPLEMENTATION-PLAN.md#shared-v1-contract) fixes the boundary.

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

A single SQLite process on a persistent Fly volume needs an awake scheduler or reliable wake path. Hosted PostgreSQL supports multiple native processes near the primary. The Worker timer only polls. Local and hosted runners share one contract. Existing apps run with agents off. With agents on, Rust can manage definitions, queue, display and decide without a model process. Progress on drafts needs a runner. Broker, vectors and Cloudflare are optional.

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

# Atom Master Plan: Full Native Universal Backend

> Historical document. See the [current roadmap](../MASTER-PLAN.md) for priorities.


## 1. Strategic Charter

| Decision Dimension | Locked Direction | Strategic Consequence |
| --- | --- | --- |
| **1. Product Scope** | **Full Native Universal Backend inside Atom** (all 21 epics natively) | Atom owns the complete backend stack — Auth, PKI, Data, Files, Realtime, Jobs, Functions, Workflows, Search/Vectors, Notifications, CMS, Commerce, IoT/SCADA, and Cloud Control — inside one cohesive Rust platform with zero mandatory external backend servers per generated app. |
| **2. Primary Beachhead** | **Atomic AI App Builder** | Every interface is designed for two clear callers: **Atomic's build-time agent** (declarative `AppSpec` plan/apply via MCP/GraphQL) and **generated web/mobile/desktop frontends** (`@absmach/atom-sdk` runtime calls with zero per-request LLM). |
| **3. Hosted Isolation Model** | **Per-App Isolated Instance First** (`1 App = 1 SQLite Fly Machine + Volume`; Shared/Dedicated Postgres for scale & enterprise) | Gives every generated app hard user/data/blast-radius isolation immediately, and frees Atom's `tenants` table inside each app database to represent that app's own B2B customer workspaces/organizations. |
| **4. Immediate 30-Day Focus** | **4 Core Kernel Foundations** (`#112` resource schemas, per-collection create/list policies, `AppSpec` plan/apply, TypeScript SDK) | Unlocks schema-safe, permission-enforced Atomic app generation before layering native realtime, jobs, CMS, commerce, and execution subsystems on top. |

Reference research and structured backlog archives live in [`research/`](../research/):
- [`universal-backend-plan-2026-11-19.md`](../research/universal-backend-plan-2026-11-19.md)
- [`atom-roadmap-and-backlog-2026-11-19.md`](../research/atom-roadmap-and-backlog-2026-11-19.md) & [`.json`](../research/atom-roadmap-and-backlog-2026-11-19.json)
- [`atom-serverless-deployment-plan-2026-11-19.md`](../research/atom-serverless-deployment-plan-2026-11-19.md)

---

## 2. Concentric Native Architecture: Scaling All 21 Epics Cleanly

To build all 21 epics natively in Rust without breaking Atom's migration rules (`scripts/check-migrations.sh`) or dual-database native SQL discipline (`scripts/check-db-boundary.sh`), Atom is structured into **four concentric native layers** inside the `atom` workspace:

```mermaid
flowchart TD
    subgraph L3["Layer 3: AI Builder Control Plane & Client Surfaces"]
        APPSPEC["src/appspec/ (Declarative AppSpec Plan / Dry-Run / Apply)"]
        MCP["src/mcp.rs (Builder + Ops MCP Tools)"]
        SDK["sdk/ts/ (@absmach/atom-sdk + CLI)"]
        UI["ui/ (Operator & App Admin Console)"]
    end

    subgraph L2["Layer 2: Native First-Party Domain Engines (Activated via AppSpec)"]
        CMS["src/cms/ (ATOM-E21: Revisions, Previews, Approvals, Locales/SEO)"]
        COM["src/commerce/ (ATOM-E17: Catalog, Exact Money Carts, Stock Leases, Orders/Payments)"]
        WF["src/workflows/ & src/notifications/ (ATOM-E12/E13: Webhooks, Durable Steps, Inbox, Push/Email)"]
        IOT["src/iot/ & src/scada/ & src/cloud_control/ (ATOM-E18/E19/E20: Telemetry, Twins, Alarms, Reconcilers)"]
        ENT["Enterprise Auth & IdP (ATOM-E15/E16: SAML, Enterprise OIDC, SCIM, OIDC Issuer)"]
    end

    subgraph L1["Layer 1: Universal Data, Event, Job & Compute Engine"]
        DATA["Validated Collections: resources + profiles JSON Schema + Relations + #143 Queries (ATOM-E03)"]
        COORD["Atomic Coordination: commitObjectChanges + Revisions + Fenced Leases (#113)"]
        EVT["Local Changefeed & Realtime: Broker-free event_outbox + Authorized SSE/WS (ATOM-E07/E08)"]
        JOBS["Durable Jobs & Scheduler: Leased Queue + Retries + Cron/One-Off Timers (ATOM-E10)"]
        SRCH["Authorized Search & AI: PG tsvector / SQLite FTS5 + Scoped Vectors + Governed AI (ATOM-E14)"]
        FN["Managed Actions & Functions: Built-in Rules + Isolated Deno Subprocess Worker (ATOM-E11)"]
        MEDIA["Media Pipeline: Pluggable Files + Resumable Sessions + Native Image Presets (ATOM-E09)"]
    end

    subgraph L0["Layer 0: High-Assurance Security & Persistence Kernel (Shipped v1 Core)"]
        IAM["Identity & AuthN (Passwords, Sessions, Refresh, OAuth, MFA/Passkeys)"]
        PDP["Online AuthZ PDP (subject_effective_grants, RBAC/ABAC, Token Ceilings)"]
        PKI["Multi-Tenant PKI (CA, CSR, EST, CRL, OCSP, PKCS#11 HSM) + Broker Callout"]
        DB["Dual Native Storage (PostgreSQL + SQLite Adapters, BlobStore, Redis Barriers, Audit)"]
    end

    L3 --> L2
    L3 --> L1
    L2 --> L1
    L1 --> L0
```

### Non-Negotiable Architectural Invariants
1. **One Permission Authority (`subject_effective_grants`):** Every new subsystem (Realtime SSE, Search/FTS, CMS Previews, Commerce Orders, Notifications, Functions) authorizes through the canonical PDP and shared listing visibility predicates — never a parallel ACL table.
2. **Paired PostgreSQL + SQLite Native Repositories:** Every new domain module exposes typed operations backed by private `postgres.rs` and `sqlite.rs` files enforced by `scripts/check-db-boundary.sh`, plus paired forward-only migrations in `migrations/` and `migrations/sqlite/`.
3. **Process Containment for Untrusted Code (`ATOM-E11`):** Customer/AI-authored JS/TS functions run in a supervised child worker process (`atom function-worker` / Deno sandbox with strict CPU/memory/egress caps) using short-lived scoped Atom tokens — never inside the Axum/Tonic process address space.
4. **Runtime Role Modes (`src/main.rs` & `src/runtime.rs`):** Keep `atom` (default combined process for `1 App = 1 SQLite Fly Machine`) while exposing `atom api`, `atom worker`, `atom job <kind>`, `atom migrate`, and `atom appspec` for horizontally scaled PostgreSQL and serverless deployments.

---

## 3. Immediate 30-Day Execution Plan: The 4 Core Kernel Foundations

### Week 1 — Foundation 1: Resource Schemas & Write-Path Validation (`#112` / `ATOM-E03-S01..S02`)
- **Database (`007_resource_profiles.sql` in PostgreSQL + SQLite):**
  - Add `profile_id` and `profile_version_id` to `resources` (mirroring `entities`), plus `enforced` on `profiles` so a collection (`(tenant_id, 'resource', kind)`) can require an active schema across every writer.
- **Shared Validation Engine (`src/authz/resources/` & `src/object_changes/`):**
  - Validate `attributes` against `profile_versions.json_schema` across `createResource`, `updateResource`, `commitObjectChanges` (create & update), and custom endpoints, preventing unprofiled bypasses when a collection has an enforced profile.

### Week 2 — Foundation 2: Per-Collection Create & App-Friendly Visibility (`ATOM-E04-S01..S02`)
- **Collection-Scoped Create Gate (`src/auth.rs` & `src/graphql/resources.rs`):**
  - Extend `auth::Scope` with `Scope::ObjectType` (`resource:<kind>`) and `create` applicability so app roles can create records in specific collections without tenant-wide `write` across all resources.
  - Support candidate-object PDP evaluation (including `owner_id` binding).
- **Owner & Published Visibility in Listings (`src/authz/sql/`):**
  - Support first-class owner-scoped grants and Object Group visibility patterns across PostgreSQL and SQLite authorized listings.
- **Hygiene Fixes (`#121`, `#122`, `#130`):**
  - Reconcile invitation `resend` handling, config-managed token retirement, and multipart upload cleanup.

### Week 3 — Foundation 3: Declarative `AppSpec v1` Plan / Dry-Run / Apply (`ATOM-E01-S02..S04`)
- **`src/appspec/` Module:**
  - Versioned `AppSpec v1` JSON Schema declaring collections (`profiles`), actions, `object_groups`, `permission_blocks`, `roles`, default member bindings, `api_endpoints`, and secret references.
  - `planAppSpec` (strict zero-side-effect dry-run diff) and `applyAppSpec` (idempotent, version-checked apply) exposed via GraphQL and builder-scoped MCP tools in `src/mcp.rs`.

### Week 4 — Foundation 4: `@absmach/atom-sdk` + Atomic Fly/SQLite Qualification (`ATOM-E05` & `ATOM-E06`)
- **TypeScript Runtime SDK (`sdk/ts/` → `@absmach/atom-sdk`):**
  - Auth (signup, login, OAuth, refresh, workspace switching), typed collection CRUD + `commitObjectChanges`, file upload/signed URLs, and typed `AtomError` (`public_contract()`).
- **Fly Machine + SQLite Volume Qualification (`ATOM-E06-S01..S02`):**
  - Owner-safe maintenance locks, CLI subcommands, and end-to-end Atomic prompt → `AppSpec` → generated frontend → live persistence, regeneration, and off-host backup/restore qualification.

---

## 4. Complete Master Roadmap Across All 21 Epics (Waves 1–6)

| Wave | Target Horizon | Epics Covered | Native Capabilities Delivered |
| --- | --- | --- | --- |
| **Wave 1: App Kernel & AI Control Plane** | **Days 1–30** | `ATOM-E01`, `E02` *(core)*, `E03` *(core)*, `E04` *(core)*, `E05`, `E06` *(Fly SQLite)* | Resource schemas (`#112`), collection-scoped create & owner/group listings, `AppSpec v1` plan/apply, MCP builder tools, `@absmach/atom-sdk`, isolated Fly SQLite launch + restore qualification. |
| **Wave 2: Events, Realtime, Jobs & Media** | **Months 2–3** | `ATOM-E07`, `E08`, `E09`, `E10`, `E06-S04` *(Serverless)* | Broker-free `event_outbox` changefeed + commit-safe replay cursors; Authorized SSE/WebSocket subscriptions with instant revocation invalidation; Durable leased `jobs` + cron/one-off scheduler; Resumable uploads, version-bound signed URLs & native image presets; `atom api`/`worker` Lambda + Postgres scale-to-zero. |
| **Wave 3: Content (CMS), Search/AI & Notifications** | **Months 3–4** | `ATOM-E21`, `ATOM-E14`, `ATOM-E13` | **Native Headless CMS** (draft/published revisions, preview tokens, revision-bound editorial approvals, locales/slugs/SEO, scheduled publish); **Permission-aware Search & AI** (`PG tsvector` + `SQLite FTS5`, scoped vectors, governed model/RAG proxy); **Notifications** (durable user inbox, templated email, Web Push/FCM/APNs). |
| **Wave 4: Execution, Workflows & Native Commerce** | **Months 5–6** | `ATOM-E11`, `ATOM-E12`, `ATOM-E17` | **Managed Actions & Deno Functions** (declarative rules + isolated Deno worker sandbox with scoped invocation tokens); **Workflows & Webhooks** (signed outbound webhooks, verified inbound callbacks, durable multi-step workflows); **Native Commerce Engine** (exact-money catalog/variants, server-authoritative carts/taxes, leased stock reservations, payment reconciliation, orders/fulfillment/returns). |
| **Wave 5: Enterprise Identity, Multi-App SSO & Scale** | **Months 6–7** | `ATOM-E02` *(MFA/Passkeys)*, `ATOM-E15`, `ATOM-E16`, `#99`, `#131` | Native TOTP/MFA & WebAuthn Passkeys; Inbound Enterprise OIDC/SAML + SCIM directory sync; Atom as full OIDC Provider + opt-in multi-app SSO; `#99` tenant-local human identities + `atom export`/`import` SQLite-to-Postgres live graduation (`#131`). |
| **Wave 6: Connected Devices, SCADA & Cloud Control** | **Months 7–9** | `ATOM-E18`, `ATOM-E19`, `ATOM-E20` | **Native IoT/IIoT** (MQTT/HTTP telemetry ingestion, historian retention/downsampling, desired/reported device twins, command acks on top of PKI/EST); **Supervisory SCADA** (industrial/OPC-UA quality/timestamps, durable alarm/ack state machine, edge store-and-forward); **Cloud Resource Control Plane** (provider credentials, desired/observed state reconcilers, quotas & finalizers). |

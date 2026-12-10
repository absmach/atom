# Atom — Identity & Authorization Service

Lightweight replacement for Keycloak — single Rust binary backed by PostgreSQL or SQLite. Built for Magistrala IoT platform but generic enough for any cloud-native system.

## Stack

- **Language:** Rust (edition 2021)
- **HTTP framework:** Axum 0.7
- **APIs:** GraphQL (async-graphql `=7.2.1`, depth/complexity/introspection limits) + gRPC (Tonic 0.12 + tonic-health). The legacy tenant Axum handlers are **unmounted** (see `routes.rs`); the dead authz REST handler module has been removed.
- **Database:** PostgreSQL or SQLite via sqlx 0.8.6, selected by `DATABASE_URL`. Private per-domain adapters execute native SQL for each backend (dynamic `query`/`query_as`; the `macros` feature is enabled only for `migrate!` — query macros are not used, so no compile-time DB is required). SQLite uses persistent local storage and permits one Atom process per database.
- **Auth:** argon2 (password hashing); keyed HMAC-SHA256 under the deployment KEK for access-token and shared-key verification (argon2 fallback for access tokens without a KEK); **ES256** JWTs via `p256` with `kid` rotation + JWKS (tokens carry identity/session, never permissions)
- **PKI:** `rcgen`/`ring`/`ocsp`/`x509-parser` (certificate issuance, CSR, renewal, CRL, OCSP)
- **Runtime:** Tokio (full features)
- **Testing:** `cargo test`; DB-gated integration tests in `crates/atom/tests/it/` are `#[ignore]` and run in CI against Postgres with `--include-ignored`, one module at a time against a fresh database

## Project Layout

A Cargo workspace. Each crate depends only on the ones above it in this list,
so a change recompiles its own crate and those below. Moved modules are
re-exported from `atom` (and from each crate's root) at their old paths, so
`crate::config`, `atom::identity` and the like still resolve.

```
crates/
  atom-proto/        — gRPC bindings, generated once by tonic-build from proto/
  atom-core/         — foundation, no Atom dependencies:
  │  config.rs         Config, read from env vars (incl. ADMIN_ENTITY_ID, ADMIN_SECRET)
  │  db/               Database (Postgres | SQLite), transactions, codecs, migrations
  │  error.rs          AppError → HTTP/GraphQL responses; db_err() helper
  │  models/           typed domain enums and structs (all sqlx::Type + serde)
  │  metrics.rs        the metrics façade (Prometheus behind the `metrics` feature)
  │  crypto.rs, request_id.rs, schema.rs, shutdown.rs, build_info.rs, broker_topic.rs
  atom-storage/      — the BlobStore interface, StorageResolver, memory adapter,
  │                     conformance suite, and the feature-gated object_store adapter
  │                     (local/S3/GCS/Azure) — the only code that may name a storage
  │                     SDK (check-db-boundary.sh)
  atom-callout/      — external policy callouts (HTTP and gRPC transports)
  atom-platform/     — runtime services:
  │  state.rs          AppState, cloned into every handler
  │  audit.rs          audit writer and commit-with-outbox helpers
  │  cache/, events/, keys.rs (ES256 signing keys), mail.rs, rate_limit.rs,
  │  http_server.rs, connection_limit.rs
  atom-domain/       — identity and tenancy, one crate because they call each other:
  │  auth.rs           ES256 verify, Bearer/cookie extraction, AuthContext; control-plane
  │                     gates (has_capability_in_scope / require_any_capability /
  │                     require_read_access); RequireManage + has_global_manage()
  │  identity/         handlers, service (writes auth.login audit events), access
  │                     tokens, refresh tokens, repositories
  │  authz/            PDP (engine.rs: batch-loads role capabilities, RBAC/ABAC,
  │                     deny-overrides-allow) and repo.rs (effective_grants_for_subject()
  │                     over the canonical subject_effective_grants() SQL function)
  │  tenants/, guardrails/, managed_by/, protected_objects/, object_changes/, purge/
  atom-pki/          — certificate authorities, profiles, issuance, renewal, CRL/OCSP,
  │                     lifecycle, EST enrollment
  atom-files/        — files as resources of kind `file`: upload/replace/delete/download,
  │                     sniffing, signed URLs, `/files` routes, the blob deletion worker
  atom-broker/       — broker auth: Atom serving FluxMQ's `broker.auth.v1.AuthService`
  │                     directly (off by default); Authenticate/Authorize over the
  │                     credential + PDP paths; the topic grammar is atom-core's broker_topic
  atom-api/          — the APIs:
  │  routes.rs         live router: GraphQL, gRPC, auth/session REST, custom endpoints,
  │                     JWKS, health/live, health/ready, cert artifacts (rate limit + CORS)
  │  graphql/          schema + per-domain resolvers (the live admin/API surface)
  │  grpc.rs           Tonic services: AuthService, AuthzService.Check, CertificateService
  │  mcp.rs            MCP server (`POST /mcp`, stateless Streamable HTTP, Bearer-only):
  │                     each tool is a fixed GraphQL document run with the caller's
  │                     AuthContext, so it inherits every gate/audit path
  │  health.rs, api_endpoints/
  atom/              — the binary:
     main.rs, runtime.rs  startup: config, DB, migrations, bootstrap, servers
     bootstrap.rs      optional idempotent YAML bootstrap (ATOM_BOOTSTRAP_FILE):
     │                  tenants, entities+credentials, resources, principal & object
     │                  groups, permission blocks, roles, assignments, direct policies
     contract_tests.rs  cross-crate contract tests (wire formats, schemas, enums)
     tests/it/         all integration tests, one binary (`cargo test --test it`)
migrations/          — Postgres; migrations/sqlite/ for SQLite
```

## Architecture Patterns

- **Layered:** handler → service/engine → repo. Handlers only do HTTP concerns; business logic lives in service/engine; repo only does DB.
- **AppState** is cheaply cloned (Arc internally via pool) and injected via Axum's `State` extractor.
- **Error handling:** `AppError` is the single error type across all layers. `db_err()` converts `RowNotFound` to `AppError::NotFound`. Postgres unique-violation (code 23505) maps to 409.
- **Typed enums:** all constrained domain fields (`EntityKind`, `Effect`, `ScopeKind`, etc.) are Rust enums deriving `sqlx::Type` + serde. Invalid values are rejected at deserialization — no manual validators in handlers.
- **No special user type:** every principal is an `Entity` with a `kind` field.
- **Online authorization:** tokens carry no permissions; every authz check (GraphQL `authzCheck` / gRPC `AuthzService.Check`) hits the DB, so revocation and policy changes take effect immediately.
- **One canonical grant expansion:** the `subject_effective_grants(uuid)` SQL function (in migration `001`) is the single "what does this subject hold" expansion for the *runtime* path. The PDP (`engine::evaluate`), `explain`, and the control-plane gates consume it through `repo::effective_grants_for_subject`; the authorized-listing readers (`authorized_object_ids` for entity/resource/group) select from it directly and filter candidates with the shared `grant_scope_matches(...)` SQL predicate, which mirrors the PDP's Rust `scope_values_match` (a parity test pins them together); the same predicate filters a scoped access token's ceiling rows (`credential_permission_limit_scopes`) inside those listings, so listing and PDP ceiling semantics cannot drift either. The scope_mode→(scope_kind, scope_ref) mapping lives once in the `permission_block_scopes` view. Group membership is resolved recursively; each grant carries its own scope/effect/conditions. Do not reintroduce a per-reader flattener or a parallel listing evaluator. Every *subject-forward decision/visibility* reader is now on the canonical expansion: the entity/resource/group authorized listers, the tenant-listing visibility filter (`tenants::repo::list_tenants`), and the audit tenant-scoping filter (`tenant_ids_for_action_on_object_kind`). `effective_access_edges()` survives only where the canonical subject-forward expansion does not fit: the **reverse** assignment-time guardrail validators in `guardrails.rs` (which resolve role/group → affected subjects, the opposite direction), the **policy-object lookups** in `authz/repo.rs` (id → object kind / owning tenant, using the edge view as a convenience over `direct_policies`+`role_assignments`), and the **assignment-metadata** listers (`subject_role_assignments`, which list raw assignments, not effective access). Do not route a subject's effective-access decision through `effective_access_edges()`.
- **Three channels — DB audit, domain events, stdout observability.** `audit_logs` (the persisted compliance trail) is written by `audit::write()` / `write_hot_path()`, **fire-and-forget** — it logs failures but never propagates them to the caller. That set is unchanged: auth (`auth.login`/`signup`/`credential_authenticate`), authz (`authz.check`/`explain`), `entity`/`resource` update+delete, the `*.restore`/`*.purge` admin ops, certs, credentials, `action_assignment_rule`. `event_outbox` (the broker feed) is **transactional** — enqueued inside the mutation's own transaction, so a published event can never describe a mutation that rolled back. Observability is **stdout/stderr only** — `log_audit_event` emits a structured tracing line per event (level keyed to outcome, `details` included).

  Mutations must go through one of two commit helpers in `audit.rs`, which take the caller's open `Transaction` **by value** and own the commit:
  - `commit_with_audit(pool, tx, events_enabled, &event)` — for the DB-audited set above. Enqueues the outbox row in `tx`, commits, then writes `audit_logs` through `write()`. The asymmetry is deliberate: the outbox is atomic with the mutation; the audit row is not, so audit storage can never fail an already-valid domain operation. A crash between the commit and the audit insert loses the audit row — accepted.
  - `commit_with_observation(tx, events_enabled, &meta, &details)` — for everything else (**create** mutations and the non-audited update/delete paths: group/role/tenant/profile/api_endpoint/permission_block/role_assignment/direct_policy/action). Enqueues the outbox row in `tx`, commits, then logs. Never touches `audit_logs`.

  Failures are reported by the transport layer with `audit::observe_error(pool, events_enabled, &meta, &details, err)` (logs + enqueues a `deny`/`error` event per `AppError::audit_outcome()`, error string folded into `details`). Rules: (1) a resolver calls `observe_error` **only on the `Err` branch** — the success event belongs to the repo, inside the transaction; (2) never call both `write` and an observe helper for one operation — `write` already logs; (3) a repo function must not read after its own commit and then return `Err`, or the caller will log a failure for an operation whose success event is already published — read the row you intend to return **inside** the transaction (see `fetch_entity` / `fetch_resource` / `fetch_group` / `fetch_permission_block`); (4) `transport` in `details` is supplied by the caller, never hardcoded in a repo. Forward-compat for request-id correlation (option D): extend `AuditMeta` with `request_id: Option<String>` — the single insertion point.
- **A committed mutation must never be able to lose its event.** Every mutation that publishes a domain event enqueues it inside that mutation's own transaction. Service functions therefore expose `*_in_tx` variants that take `&mut Transaction` and leave the commit to the caller (`identity::service::create_password_in_tx`, `create_shared_key_in_tx`, `revoke_credential_in_tx`, `access_tokens::{create,replace_..._permissions,revoke}_*_in_tx`, `certs::service::{issue_certificate,issue_certificate_from_csr,renew_certificate,revoke_certificate,revoke_entity_certificates}_in_tx`, `keys::rotate_in_tx`, `identity::repo::revoke_session_in_tx`); the transport calls one, then `audit::commit_with_audit`. The pool-taking wrapper of each is kept for tests and internal callers and just opens/commits a transaction. `issue_certificate*_in_tx` runs each serial-collision retry in a nested transaction (a SAVEPOINT), because a unique violation aborts the current (sub)transaction and would otherwise poison the caller's. Only four `audit::write` call sites remain, and each is correct: `authz.explain` and `credential.reveal` are reads, the `auth.signup` deny branch wrote nothing, and `purge.cleanup` summarizes many independent batch transactions. The **hot path is deliberately excluded**: `write_hot_path` (`auth.login`, `authz.check`, `auth.credential_authenticate`) suppresses `Allow` by default, so those events are normally never published at all, and binding a transaction across argon2 verification to cover an off-by-default event is not a trade worth making.
- **Domain events are not membership no-ops.** `add_group_member`/`add_tenant_member` are idempotent, so publishing on every call would tell consumers membership changed when it did not. Both check `rows_affected()` and commit without an event when nothing changed; `tenant_memberships` needs `DO UPDATE ... WHERE status IS DISTINCT FROM 'active'` for that count to be meaningful, and `create_role_assignment_if_missing_in_tx` returns whether it actually inserted.
- **`event_outbox` has no foreign keys** (migration `004`). It records what happened, not what currently exists: failure events legitimately carry ids that do not exist — "tenant not found" being a common reason to fail at all — and the FK used to reject exactly those rows, so invalid-target failures were the one event class that could never publish. `ON DELETE SET NULL` also silently rewrote already-delivered rows. Do not add the constraints back.
- **Never block the runtime on file I/O.** Startup paths are wrapped in timeouts (`AmqpPublisher::connect`, the gRPC TLS load), and `tokio::time::timeout` can only cancel at an await point — a `std::fs` read on a wedged mount pins a worker thread and hangs straight through the timeout meant to prevent it. Use `tokio::fs` for anything read during startup or request handling.
- **Never borrow a second pool connection while holding a transaction.** A repo function that has an open `Transaction` must run every follow-up query on that transaction, not on `&PgPool` — a second `pool.acquire()` deadlocks a saturated pool and hangs outright at `max_connections = 1` (pinned by `deleting_role_assignment_works_with_a_single_connection_pool`). The guardrail validators that run mid-transaction (`guardrails::validate_group_member`, `validate_role_permission_block_links`) take `&mut PgConnection` for exactly this reason.

## Authorization Model (PDP)

Atom's current product model is:

```text
Action = atomic operation
Action Applicability = where an action is valid
Permission Block = scope + actions + effect + conditions
Role = named collection of Permission Blocks
Role Assignment = subject gets a Role
Direct Policy = subject gets one Permission Block directly
```

Action naming is hybrid:
- real stored objects use generic actions, for example `read` on `audit_log`, `manage` or `revoke` on `credential`, `create` or `manage` on `tenant`, and `rotate` on `signing_key`;
- scoped access administration keeps explicit actions: `role.manage` manages roles for a Permission Block scope, and `policy.manage` adds/removes assignments for that scope;
- operation checks keep operation names such as `authz.check`.

Evaluation order in `authz/engine.rs` (`evaluate` and `explain` share one context loader, `load_decision_context`):
1. Load entity (must be active) and protected object; deny if the object's tenant is not active.
2. Resolve action by name and validate it through action applicability.
3. Build the canonical grant expansion (`effective_grants_for_subject`) — direct policies + role-linked blocks, group inheritance resolved recursively, each grant carrying its own scope/effect/conditions. One batched query, no per-binding round-trips.
4. For each grant: check assignment tenant boundary, block scope, action coverage, then ABAC conditions.
5. **First DENY match → return denied immediately.**
6. Any ALLOW match → allowed; otherwise → default deny.

ABAC conditions: flat JSON object, keys are dot-paths (`entity.*`, `resource.*`, `object.*`, `tenant.*`, `context.*`), all entries ANDed. Operators: literal equality plus `eq`/`neq`/`in`/`contains`/`gt`/`gte`/`lt`/`lte` (numbers and RFC-3339 timestamps). Empty `{}` always matches; **missing paths, unknown operators, and a non-object `conditions` value all fail closed.**

## Self-Authorization

The live GraphQL/gRPC surface wraps the PDP with imperative **control-plane gates** — administrative preconditions, not object-level decisions:

**Scope gates** (`auth.rs`) — `has_capability_in_scope` / `require_any_capability` / `require_read_access` evaluate the canonical grant expansion in memory: they honour the block's own scope and effect and resolve groups recursively. They **fail closed on ABAC conditions** (several callers use a gate as the final decision, e.g. `createEntity`, which has no object to re-check): only an *unconditional* allow satisfies a gate, and *any* matching deny — conditional or not — blocks it. Object-specific authorization must still call the PDP, which evaluates the conditions the gate ignores.

**`RequireManage` extractor + `has_global_manage`** (`auth.rs`) — still used by some GraphQL resolvers; checks whether the caller holds a platform-scoped `manage` allow (directly or via a role).

**Admin bootstrap** — migration `001_initial.sql` seeds:
- Entity `00000000-0000-0000-0000-000000000001` (`atom-admin`)
- Role `00000000-0000-0000-0000-000000000002` (`atom-admin`) with all seeded actions
- Role assignment: admin entity → admin role

Set `ADMIN_SECRET` on first boot to create the password credential for `atom-admin`. Subsequent restarts with the same env var are no-ops (credential already exists). To change the admin password, revoke the old credential via the API, then restart with the new secret.

**Email change** (`POST /auth/email/change/request` / `POST /auth/email/change/confirm`, `crates/atom-domain/src/identity/service.rs`) — the dedicated verify-before-apply flow that lets a global human change the login/recovery email PR #109 deliberately kept out of the self-profile allowlist (issue #110). Scope: global humans only (`tenant_id IS NULL`), matching the self-profile restriction above; tenant-local human identities (#99) need this bound to a home tenant, which this flow does not yet do. Request requires a real session (`AuthContext::require_session` — no access token, scoped or unscoped) no older than `ATOM_EMAIL_CHANGE_MAX_SESSION_AGE_SECS` (default 900s) — the deliberate stand-in for step-up reauthentication, since Atom has no dedicated mechanism for it. Request mutates nothing; it only mints a single-use `atomc_`-prefixed token (`email_change_tokens`, mirroring `email_verification_tokens`/`password_reset_tokens`) bound to the entity, the email captured as current *at request time*, and the proposed email, superseding any still-pending token for the entity — issuance serialized on the same entity lock the confirm transaction takes, so two overlapping requests can never each miss the other's uncommitted insert and leave two honourable pending tokens. Enumeration-resistant: a proposed email already live elsewhere returns the same 202 without minting a token or sending mail. A bootstrap-provisioned identity (`managed_by = 'config'`) is refused by the shared ownership guard at request (fail fast — no dead-end token is ever minted or mailed) and again inside the confirm transaction (the authoritative gate): the YAML owns that identity's email. Confirmation is unauthenticated (the token, provable only by receipt at the proposed mailbox, is the credential) and deliberately does not require the requesting session to still be alive. Its transaction locks the entity then the canonical `entity_emails` row (same order as `sync_entity_email_from_attrs_in_tx`), fails safely — without consuming the token — if the live email no longer matches what the token captured, rechecks case-insensitive uniqueness explicitly (`lower(email)`, independent of the case-sensitive unique index, since that index's case-insensitive behavior is only an emergent property of every writer normalizing first), then atomically updates `entity_emails`, the active password credential's `identifier`, and — only if already present — the `entities.attributes.email` compatibility mirror; invalidates old-state verification/reset tokens; and revokes every session for the entity (fresh login required everywhere, same as `reset_password`). The symmetry holds in reverse: `reset_password`'s own transaction consumes any still-pending email-change token for the entity — a password recovery is a full identity-state reset, and a pre-reset pending change left alive would let a briefly-compromised session's attacker wait out the owner's recovery, then confirm and re-point password recovery at their own mailbox. Publishes the existing frozen `entity.update` event rather than a new event name (`domain-event-catalog.json`'s compatibility rule freezes the event-name set for v1; `details` gaining an optional `field` key is within that rule). `identity::service::upsert_oauth_identity`'s auto-link-by-email lookup locks both the `entities` and `entity_emails` rows it reads (`FOR UPDATE OF e, ee`, not `e` alone) specifically so it cannot commit a link against an email this flow is concurrently moving away — the same fix closes an equivalent pre-existing gap against the admin `sync_entity_email_from_attrs_in_tx` path.

## Database

- All PKs are UUIDs (`gen_random_uuid()` via pgcrypto).
- `entities` and `groups` have a composite unique index on `(name, tenant_id)` — name uniqueness is per-tenant.
- **Object group membership is many-to-many.** `object_group_entities` / `object_group_resources` are keyed `(group_id, member_id)` (migration `009`), so an entity or resource belongs to any number of object groups — overlapping sets a hierarchy cannot express. Adds are additive (`ON CONFLICT ... DO NOTHING`, idempotent), never a silent move; removal is two distinct operations, remove-from-one and remove-from-all, and each caller names which it means. Membership is mutated **only** through the explicit `add*ToObjectGroup` / `remove*FromObjectGroup` / `clear*ObjectGroups` mutations — the old `parent_group_id` attribute is rejected on create/update, because a scalar attribute cannot express a set and silently ignoring it would leave a caller believing it had placed the object in a group. The **group hierarchy stays a tree** (`object_group_hierarchy PRIMARY KEY (child_id)`): a group has one parent. The `group_entity_parents` / `group_resource_parents` views are membership, not parentage — the names predate the change.
- `actions` unique on `name`; `action_applicability` defines valid object kind/type pairs.
- Migrations are embedded in the binary at compile time via `sqlx::migrate!("./migrations")` and run automatically on startup (no runtime CWD dependency). The launch baseline is the single `migrations/001_initial.sql`; after launch, add forward-only `NNN_<name>.sql` migrations rather than editing the applied baseline. Adding one requires a rebuild.
- **Soft delete:** entities, groups, roles, resources, and tenants carry a `deleted_at`/`deleted_by` tombstone. Delete mutations set the tombstone (they do not hard-`DELETE`) and fire immediate side effects (entity delete also marks `status = inactive` and revokes its credentials + sessions; tenant delete marks `status = deleted` and revokes child sessions). Group/role/resource soft delete leaves `status` unchanged. Every read/authz/listing/login query still filters `deleted_at IS NULL` — a new query over these tables must include it unless it intentionally exposes tombstones behind an admin-only deleted filter. Name/alias unique indexes are partial (`WHERE deleted_at IS NULL`) so names free on delete. Authorized listings also exclude objects whose owning tenant is not `active` (a soft-deleted/frozen/inactive tenant), matching the PDP's tenant-lifecycle deny. Physical removal is the `purge` background job (`crates/atom-domain/src/purge.rs`, `ATOM_PURGE_*`, disabled by default) or the explicit admin `purge{Entity,Group,Resource,Role,Tenant}` mutations; all reuse FK cascades — tenant-owned groups/roles/resources are `ON DELETE CASCADE` (not `SET NULL`) so purging a tenant removes them rather than turning them into global rows. The per-type purge mutations physically delete a row that is **already soft-deleted** (they require `deleted_at IS NOT NULL` and refuse a live row), bypass the retention window, are **platform-admin only** and audit-logged (`*.purge` events), and are irreversible; `purgeRole` additionally GCs permission blocks left orphaned by the removal, mirroring the background job's `purge_roles`. Because `permission_blocks.object_id`, `direct_policies.subject_id`, and `role_assignments.subject_id` are bare UUIDs with **no foreign key**, every physical-removal path also deletes the authz rows that reference a purged id — object-scoped blocks granting access *on* it (which cascade to their actions, role links, and direct policies) and the direct policies / role assignments granting *to* it — through one canonical helper, `authz::repo::purge_authz_references_for_ids`, fed the full set of doomed UUIDs. All paths share it: the explicit `purge{Entity,Resource,Group,Role}` mutations (entity purge also folds in its cascaded credential ids; role purge covers the role *as an object*), `purgeTenant` and the background retention job (both first collect the tenant + all cascaded children — entities, their credentials, groups, roles, resources — via `tenants::repo::tenant_purge_object_ids`, then run the cleanup). A direct policy / role assignment is itself a protected object (`object_kind = 'policy'`, keyed by its row id), and it gets removed by many paths — direct/bulk delete and FK cascade from tenants, roles, and permission_blocks — so app-level capture at each call site is incomplete. Instead a DB trigger (`purge_blocks_targeting_policy`, defined in `migrations/001_initial.sql`) enforces the invariant: an `AFTER DELETE` trigger on `direct_policies`/`role_assignments` deletes `permission_blocks WHERE object_id = OLD.id` whenever a policy row is removed by **any** means (row-level triggers fire on cascade-deleted rows too); deleting those blocks cascades to the policies referencing them, re-firing the trigger to a fixpoint. So no dangling grant survives any purge, policy delete, member removal, or cascade — no application code needs to special-case the policy-object kind.
- **Restore (undelete):** while a row is still tombstoned (i.e. not yet purged), the `restore{Entity,Group,Resource,Role,Tenant}` mutations reverse the soft delete by clearing `deleted_at`/`deleted_by` (entity/tenant also re-set `status = active`; a restored role's permission blocks survived the delete, so its grants resume in the PDP immediately). The retention window is enforced implicitly — a purged row is gone, so anything still tombstoned is restorable. Restore is **platform-admin only** (`manage` on `Scope::Platform`) and audit-logged (`*.restore` events), because reinstating an identity/role/group re-grants the access it carried. Credential handling differs by scope: **`restoreEntity` keeps the entity's own credentials and sessions revoked** (an individual delete is a targeted removal, so recovery requires credential re-issue / password reset), whereas **`restoreTenant` reactivates the non-certificate child credentials** that *that* delete revoked — identified by the `tenant_deleted` revocation marker stamped in `credentials.metadata` — so members can sign in again with their existing passwords/API keys and the tenant is operational. Two guards keep that marker authoritative: tenant restore reactivates only credentials of children that are **not themselves individually soft-deleted** (`entities.deleted_at IS NULL`), so a child deleted after the tenant still requires `restoreEntity` + re-issue; and any later revocation **overwrites the provenance** — an explicit `revoke_credential` re-stamps `revocation_reason = 'manual'`, so a deliberate admin revocation is never resurrected by a subsequent tenant restore. Certificates stay revoked in both cases (their revocation is published via the CRL and cannot be safely undone — re-issue is required), and sessions stay revoked so a fresh login is required. Restore fails with a conflict if the name/alias/email was re-taken by a live row during the window (the partial unique index raises; mapped via `error::restore_conflict`), or if the row's owning tenant is still soft-deleted (restore the tenant first — restoring a tenant un-hides its children automatically since they were never individually tombstoned).
- GIN indexes on `attributes` JSONB columns in `entities` and `resources`.

## API Key Format

`atom_<32-hex-credential-id>_<64-hex-secret>`

The credential ID is embedded in the key for O(1) lookup without a full-table scan. The verifier is a keyed HMAC-SHA256 digest (`secret_lookup_hash`, KEK-keyed, constant-time compare; argon2 `secret_hash` fallback when no KEK); shown only once on creation.

## Rust Patterns & Conventions

### Error handling
- Use `?` for propagation throughout. At external boundaries (DB, JWT, argon2) convert with `.map_err(|e| AppError::...)` or `db_err()`.
- Never `unwrap()` in non-test code unless the invariant is truly compiler-provable. Use `expect("reason")` only when you can justify why it can't fail.
- `anyhow` is for `main` and startup code only. All library/handler code uses `AppError`.

### Enums and exhaustive matching
- Never use a `_` wildcard catch-all when matching on project enums (`Effect`, `ScopeKind`, `GrantKind`, etc.). The compiler will catch unhandled variants when new ones are added — that's the point.
- Wildcard is acceptable only for third-party or `std` error/status types where exhaustiveness isn't a goal.

### Borrowing
- Prefer `&str` over `&String` and `&[T]` over `&Vec<T>` in function signatures unless you need ownership.
- Avoid `.clone()` in hot paths (request handling, PDP evaluation). Clone is fine at startup and in tests.

### Iterators over loops
- Prefer `.iter().filter().map().collect()` chains over `for` loops with `push`. Use `for` only when side effects or early returns make a chain unreadable.
- `.collect::<HashSet<_>>()` then `.into_iter().collect::<Vec<_>>()` is the idiomatic dedup pattern (used in engine for role_ids).

### Async
- Never call blocking I/O inside an async function without `tokio::task::spawn_blocking`. DB calls via sqlx are non-blocking by design.
- Fire-and-forget tasks (e.g. audit writes that don't need a result) can use `.await` inline — `tokio::spawn` is only warranted when the work must outlive the request or truly run concurrently.

### Derives — conventional ordering
```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
```
Order: `Debug`, `Clone`, `Copy` (if applicable), `PartialEq`, `Eq`, `Hash` (if applicable), then serde, then sqlx/axum traits.

### Tests
- Unit tests go in a `#[cfg(test)] mod tests` block in the same file as the code under test.
- Integration tests that need a real DB go in `crates/atom/tests/it/` (a module per suite, listed in `main.rs`) and require `DATABASE_URL` to be set; add a `#[ignore]` attribute if you want `cargo test` to skip them by default.
- Use `insta::assert_json_snapshot!` for JSON response assertions.
- Never assert on exact `Uuid` or timestamp values — assert on structure and relevant fields only.

### Clippy
Run before committing:
```bash
cargo clippy -- -D warnings
cargo fmt --check
```

## Development

```bash
# Start Postgres only (Docker), for host `cargo run`
make db

# Run (auto-applies migrations)
cargo run

# Type check only
cargo check

# Run unit tests (no DB required)
cargo test

# Run the DB-gated tests too (needs DATABASE_URL). The suites share one
# binary and one database, so run one module at a time against a fresh
# database, as CI does:
cargo test --test it m25_cache_invalidation:: -- --include-ignored --test-threads=1

# Lint
cargo clippy -- -D warnings
cargo fmt --check

# Protobuf. The Rust bindings are NOT checked in — atom-proto's build.rs runs tonic-build on
# every compile into cargo's OUT_DIR, so editing a .proto and rebuilding is
# enough for code. `make proto` also regenerates apidocs/grpc-reference.md,
# which IS checked in and goes stale silently without it.
make proto
make proto-lint    # protos Atom owns
make proto-check   # vendored broker contract vs upstream
```

Environment variables: create `.env` in the repo root (gitignored) — see the Quick Start block in `README.md` for a working default. Required: `DATABASE_URL`. Signing uses ES256 keys bootstrapped/loaded at startup — there is no `JWT_SECRET`. `ATOM_KEY_ENCRYPTION_KEY` is the single root AES-256-GCM key encrypting all recoverable secrets at rest (signing private keys and retrievable credential secrets such as shared keys); it is required to create shared keys, and also required whenever `ATOM_REFRESH_TOKENS_ENABLED=true` (opaque refresh tokens, off by default — see `docs/content/docs/authentication/jwt.mdx`).

Optional: `ADMIN_SECRET` — if set, bootstraps the admin entity's password on first boot.
Optional: `ADMIN_ENTITY_ID` — override the seeded admin UUID (default `00000000-0000-0000-0000-000000000001`).
Optional: `ATOM_BOOTSTRAP_FILE` — path to a YAML file (`crates/atom/src/bootstrap.rs`) applied idempotently after migrations to provision the RBAC baseline (tenants, entities + credentials, groups, permission blocks, roles, policies); runs alongside the env-var bootstrap. See `config/examples/bootstrap.yaml`.

The runtime is production-hardened: configurable DB pool, five-category IP rate limiter, GraphQL depth/complexity/introspection limits (introspection **off** by default — opt in with `ATOM_GRAPHQL_INTROSPECTION_ENABLED=true`), per-route body limits, encryption at rest for recoverable secrets (signing keys, shared keys), audit retention, a `/health/ready` readiness probe, and graceful shutdown on SIGINT/SIGTERM (both the HTTP and gRPC servers drain in-flight requests before exit).

### gRPC transport security

The gRPC server (`crates/atom-api/src/grpc.rs`) supports optional in-process TLS, off by default.
Set `ATOM_GRPC_TLS_CERT_PATH` + `ATOM_GRPC_TLS_KEY_PATH` (PEM) to enable
server-side TLS; additionally set `ATOM_GRPC_TLS_CLIENT_CA_PATH` to require and
verify client certificates (**mTLS**). Setting only one of cert/key fails fast at
startup; a configured-but-unreadable file fails before the server reports
`serving`. When TLS is **not** configured the transport is **plaintext** — it
must then be confined to a private network or a service mesh that provides
transport security, and a startup warning is logged. (The HTTP rate limiter does
not cover gRPC; see backlog #10.)

### Broker auth callout

A message broker delegates connect-time credential checks and per-topic access
control to an external gRPC service. Atom implements that contract itself
(`crates/atom-broker/src/`), so a broker can be pointed straight at Atom with **no
adapter service in between**. The proto is vendored verbatim from FluxMQ at
`proto/broker/v1/auth.proto` as a **byte-identical** copy, so drift is a plain
`diff` — `scripts/check-vendored-proto.sh`, which CI runs against the ref pinned
in `proto/broker/v1/REF`. Atom's notes live beside it in `VENDOR.md`, never in
the proto itself: a check that has to forgive expected differences stops
catching the one that matters.

Because Atom does not own that file, it is excluded from `buf.yaml`'s lint and
breaking rules (its style is upstream's, and editing it would break the
byte-for-byte match) and from `buf.gen.yaml`'s inputs — `protoc-gen-doc` writes
one file per invocation, so including a second package does not extend
`apidocs/grpc-reference.md`, it **replaces** it and Atom's own gRPC surface
vanishes from the docs.

The `package broker.auth.v1` line **is** the contract — the path a broker dials
is derived from it. It is vendor-neutral on purpose: the messages carry no
FluxMQ concept, so naming the package after one implementation would put that
name in every peer's public wire surface. Changing it is a breaking wire change:
a broker dialling the new path against a service still serving the old one gets
`UNIMPLEMENTED`, so Atom, the broker, and any adapter service must be deployed
together.

Config (`ATOM_BROKER_*`), all optional:

| Variable | Default | Meaning |
|---|---|---|
| `ATOM_BROKER_AUTH_ENABLED` | `false` | mount the callout |
| `ATOM_BROKER_TOPIC_TEMPLATE` | `{resource}/#` | comma-separated templates, tried in order |
| `ATOM_BROKER_TOPIC_MODEL` | *(none)* | the app model topics address, `Model` (by id) or `Model.field` (by a `@unique` field); without one, every topic outside the allow list is refused |
| `ATOM_BROKER_CREDENTIAL_KIND` | `password` | `password` or `shared_key` |
| `ATOM_BROKER_TOPIC_ALLOW` | *(empty)* | comma-separated MQTT filters authorized **without consulting the rules** |

`ATOM_BROKER_TOPIC_ALLOW` is the only authorization bypass in the callout. It
exists because brokers carry operational topics that address no object — a
health probe such as `hc/<tenant>` names nothing Atom can resolve, so no policy
could describe it and every request for it would be denied. Patterns are
ordinary MQTT filters (`+` one segment, `#` the remainder); use the narrowest
one that covers the topic, since `#` alone grants the broker everything. The
broker's topic is matched literally and a broker `#` is only admitted by a
pattern that is itself `#` at that position — otherwise `hc/+` would quietly
admit a subscription to the whole `hc` subtree.

**Off by default for a security reason, not a rollout one.** It is the only gRPC
service here with no bearer token to check — a broker's callout client cannot
send one — so it authenticates its caller at the transport, via
`ATOM_GRPC_TLS_CLIENT_CA_PATH`. Mounted on a plaintext listener, anything that
can reach the port can authenticate and authorize as any principal. Enable it
with a client CA that signs brokers and nothing else. A startup warning fires if
it is enabled without one.

Two invariants worth not relearning:

- **Denials are answers, not errors.** Every rejection — bad password, unknown
  entity, unparseable topic, policy deny, *rate limit* — returns a successful RPC
  carrying a false verdict. Only infrastructure failure returns a gRPC error. A
  broker wraps this callout in a circuit breaker, and a tripped breaker rejects
  **every** client connection; one device retrying a stale password must not be
  able to take the broker's whole auth path down. Rate limiting is on that list
  because it is the failure a bad client can trigger at will.
- **The app's rules decide, in the record's tenant.** A topic names a record
  of `ATOM_BROKER_TOPIC_MODEL`, by id or by a `@unique` field, and the app's
  `publish` and `subscribe` rules decide on it in the tenant the record is in.
  A `{tenant}` template segment, when present, only narrows the lookup — it is
  deliberately **not** checked against the subject's tenant, because that call
  belongs to the rules, not to a hardcoded equality test.

An adapter service is still right where the mapping needs more than a grammar —
route resolution, multi-service composition. Both speak the same wire contract,
so a deployment picks one by pointing the broker's `auth.external.url` at Atom
or at the adapter.

## Callouts (external policy hooks)

Atom can consult an external policy service before executing configured
GraphQL resolvers or gRPC methods, and refuse the operation on a DENY.
Pattern is a Rust port of magistrala v0.14's `pkg/callout` + per-domain
middlewares.

- **Config-driven**, per-operation opt-in. `callouts.yaml` (loaded when
  `ATOM_CALLOUTS_FILE` is set) lists reusable HTTP or gRPC `endpoints:` and a
  set of `operations:` that opt in by resolver name (GraphQL) or
  fully-qualified method (gRPC). Kill-switch: `ATOM_CALLOUTS_ENABLED=false`.
  Env overrides per endpoint id: `ATOM_CALLOUT_<UPPER_ID>_URL`, `_ADDRESS`,
  `_TIMEOUT_MS`. See `callouts.example.yaml`.
- **Two transports, one wire shape.** HTTP (POST/GET, TLS + mTLS via reqwest)
  and gRPC (tonic client of `atom.v1.CalloutService/Check` — see
  `proto/atom/v1/callout.proto`). Both send the same canonical envelope
  (operation, surface, request_id, time, actor, args, extra); GET flattens
  it to a query string for magistrala v0.14 parity.
- **Field selection.** Each operation entry has an `include:` list of
  dot-paths (`actor.entity_id`, `args.input.name`) — a whitelist. `extra:` is
  a static payload merged in from config. Independent of `include:`, a hard
  denylist strips keys named `secret`, `password`, or `key` at any depth as
  a safety net.
- **Chain semantics.** Multiple endpoints per operation run **sequentially,
  fail-fast** — all must ALLOW for the operation to proceed. First non-ALLOW
  short-circuits with the endpoint's reason. Transport error / timeout
  applies the per-endpoint `on_error:` policy (default `deny` — matches
  atom's default-deny invariant).
- **Where it runs in the request pipeline.** For both surfaces:
  authn → **callout** → scope gates (`RequireManage` / `require_any_capability`) →
  PDP → repo mutation. The extension owns the "before" hook only; overrides
  and post-hooks are deliberately out of scope for v1 (post-execution
  notifications remain the AMQP event outbox's job).
- **GraphQL wiring**: `graphql::callout_ext::CalloutExtensionFactory`
  registered on the schema builder. `parse_query` walks the parsed document,
  resolves variables, and records one pending callout per top-level field
  that has a matching entry in `CalloutService`. `execute` runs the chain
  and returns `Response::from_errors(...)` on the first DENY. Adding a new
  GraphQL op to callouts is config-only.
- **gRPC wiring**: each of the ~6 gRPC methods calls a shared
  `callout_check_grpc(...)` helper in `crates/atom-api/src/grpc.rs`, keyed by a `const`
  operation name (`callout_ops::*`). Adding a *new* gRPC method to callouts
  is config + one line here — deliberate, since the gRPC surface is small
  and generic prost reflection wasn't worth the complexity.
- **Metrics + audit.** `atom_callout_calls_total{operation, endpoint,
  transport, result}` and `atom_callout_call_duration_seconds` through the
  metrics façade. Every DENY writes an `audit_logs` row
  (`event="callout.deny"`, target_kind="callout", details include operation
  + endpoint id + reason) fire-and-forget through `audit::write`.

## GraphQL Error Contract (issue #101)

`AppError::public_contract()` (`crates/atom-core/src/error.rs`) is the one exhaustive mapping
from `AppError` to a stable `{code, message, retryable, retry_after_secs}` —
nine frozen codes (`BAD_REQUEST`, `UNAUTHENTICATED`, `FORBIDDEN`,
`NOT_FOUND`, `CONFLICT`, `PAYLOAD_TOO_LARGE`, `RATE_LIMITED`,
`SERVICE_UNAVAILABLE`, `INTERNAL`; the full contract, including retry
semantics and security rules, is `api/v1/graphql-error-contract.md`). It is
additive to, and does not replace, the REST `IntoResponse`/gRPC
`tonic::Status` conversions, which keep their own separately-frozen
behavior — this is GraphQL-only.

`graphql::auth::gql_error` is the single adapter every GraphQL resolver
failure goes through (~240 call sites); it derives `code`/`retryable`/
`retryAfterSeconds` from `public_contract()` so none of those call sites had
to change. `requestId` is deliberately *not* set there — `gql_error` has no
access to it — it is stamped centrally by `graphql::attach_error_metadata`
on every error in the final response, after `schema.execute()` returns.
That same function also defaults any error still missing a `code` (parse,
validation, depth/complexity, introspection-disabled — async-graphql's own
internal failures, which never reach a resolver) to `BAD_REQUEST`/
non-retryable. Two paths construct GraphQL errors directly and must set
`code`/`retryable` themselves rather than rely on that default: the
pre-execution transport failures in `graphql::graphql_error` (bad token,
untrusted cookie origin — these run *before* `schema.execute` and so never
reach any extension hook at all) and the callout-deny short-circuit in
`graphql::callout_ext` (an external policy decision, correctly `FORBIDDEN`,
not the generic default).

`crates/atom-core/src/request_id.rs` owns `X-Request-ID`: generation, validating an incoming
client-supplied one (bounded length, `[A-Za-z0-9._-]` only — anything else
is treated as absent, never rejected outright), and setting the response
header. Applied as the outermost HTTP layer in `routes.rs` so every
response carries it, not only `/graphql`'s — and `graphql_handler` reads
the same value back out of request extensions to stamp into every GraphQL
error, so the header and every `extensions.requestId` in that response
always match.

## Metrics

Prometheus metrics are exposed at `GET /metrics` (text exposition). All metric
emission goes through the `crate::metrics` façade — domain code calls semantic
functions (`record_decision`, `record_audit_failure`, `record_rate_limit_rejection`)
and never imports the `metrics` crate. The backend (`metrics` facade +
`metrics-exporter-prometheus`) is confined to `crates/atom-core/src/metrics.rs` behind the
`metrics` cargo feature (in `default`).

Two off switches:
- **Runtime:** `ATOM_METRICS_ENABLED=false` skips the recorder install and does
  not mount `/metrics`; the façade calls fall through to the global no-op recorder.
- **Compile-time (zero cost):** build with `--no-default-features` — the façade
  compiles to inlined no-ops and the metrics crates are not linked.

Series (v1): `atom_authz_decision_duration_seconds` (histogram, label `result`),
`atom_audit_write_failures_total`, `atom_rate_limit_rejections_total` (label
`category`), `atom_db_pool_connections` (gauge, label `state`). No tenant/entity/IP
labels — cardinality is kept bounded. Per-check query count is deliberately not a
metric (would require threading a counter through every repo call); the pool gauges
cover capacity instead.

**Security:** `/metrics` is unauthenticated by design and exposes internal
operational data. It **must** be network-restricted to the scraper (firewall,
service mesh, or a private network). Do not expose it publicly. Swapping the
Prometheus pull exporter for an OTLP push exporter later is an `init`/`render`
change in `crates/atom-core/src/metrics.rs` only — call sites do not move.

## Key Invariants

- DENY always overrides ALLOW — never change this without explicit discussion.
- Default deny — no matching allow policy means denied.
- `db_err()` must be used when converting sqlx errors in repo functions so `RowNotFound` maps correctly. Classify database failures with `error::{is_unique_violation, is_foreign_key_violation, is_check_violation}` — never compare a SQLSTATE or a driver message, which only holds on one backend.
- **Native SQL behind domain repositories.** Domain modules expose typed operations and share business/authorization rules and transaction/outbox orchestration. Private `postgres.rs` / `sqlite.rs` adapters own native SQL; `scripts/check-db-boundary.sh` enforces this boundary. There is no runtime translator or generic `db::query*` API. `crates/atom-core/src/db/` provides only pools, transactions/savepoints, migrations, codecs and SQLite runtime functions. Canonical authorization SQL is shared through `crates/atom-domain/src/authz/sql/`, never copied into per-reader evaluators. Tests use explicit backend SQL in a test-only fixture runner. Each new `NNN_<name>.sql` requires a same-named SQLite migration; do not edit applied migrations. SQLite table/CHECK/index definitions use only SQLite built-ins; triggers may call registered `atom_*` functions. SQLite is single-process: `BEGIN IMMEDIATE` serializes writers, and no operation may borrow a second connection while holding a transaction. SQLite `INSERT ... SELECT` followed by an upsert requires a `WHERE` (even `WHERE true`) to avoid grammar ambiguity. Writes returning `revision` must explicitly increment it because SQLite RETURNING does not observe AFTER-trigger updates.
- API keys are one-time reveal — the plaintext secret is never stored; once the creation response is sent it cannot be recovered.
- No `PUT /groups/:id` — groups are immutable after creation (name/tenant change would break policy references).
- Enum variants must stay in sync with DB CHECK constraints — changing a variant's serialized name is a schema-breaking change requiring a migration.
- `audit::write()` must never be `?`-propagated — it is always fire-and-forget to avoid blocking auth decisions on audit failures.
- `subject_effective_grants(uuid)` (in migration `001`) is the one canonical grant expansion for the runtime path — the PDP, `explain`, the control-plane gates, and the authorized-listing readers all consume it (the listers add the shared `grant_scope_matches` SQL predicate, which mirrors the PDP's Rust scope matching). Do not add a second flattener, a per-listing-reader role expansion, or a parallel listing evaluator. The tenant-listing visibility filter and the audit tenant-scoping filter are on the canonical expansion too. `effective_access_edges()` is now confined to readers the subject-forward expansion cannot serve: the reverse assignment-time guardrail validators (`guardrails.rs`), the policy-object id→kind/tenant lookups, and the assignment-metadata listers. Never route a subject's effective-access decision through it.
- A group scope is matched against an object's **whole** membership set, never one arbitrary group. `grant_scope_matches(..., p_parent_groups UUID[], p_ancestors UUID[])` and its Rust mirror `scope_values_match` both take sets; `AuthzObjectRecord`/`ProtectedObject` carry `parent_group_ids`, aggregated on the object's own row rather than joined (a join projecting the group multiplies listing rows and lets `fetch_optional` keep one arbitrary membership). `ancestor_group_ids` is the union of the ancestors of every membership group, so an object in two subtrees is reachable from either. Reading membership through a single-valued path is how grants get silently dropped — non-deterministically, which is the worst failure mode this codebase has.
- Role-linked permission blocks carry their own effect and conditions through expansion — a role-linked deny must override, and a role-linked conditional must stay conditional. Never re-flatten role edges to a hard-coded `allow`/`{}`.
- Permission blocks are shared and immutable: never `DELETE FROM permission_blocks` by role. Unlink the role's links, then GC only blocks left unreferenced (`unlink_role_blocks_and_gc`).

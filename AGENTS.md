# Atom v2

Atom runs applications whose **data model and access rules are defined together**.
Treat storage, queries and writes as first-class alongside identity and authorization.
For a new feature, describe the records, their relationships and lifecycle, who
can see or change them, and how the database enforces that result at scale.

- Keep the runtime product-neutral. A webshop order, a Clara workspace and a
  Magistrala meter are examples for testing a design. Product models, role
  names and workflows belong in the app's Cedar schema and policies.
- Keep Atom generic. Do not overfit it to one use case: no special cases,
  defaults, limits, indexes or query strategies that only pay off for one
  product's data or workflow. Judge a change against several different apps,
  such as a webshop, a workspace tool, device fleets and a simple service.
- If a task, request or finding would tune Atom to one use case, stop and
  report it before implementing. Name the use case, what becomes specific to
  it, the effect on other apps and the generic alternative, including
  solving it in the app's schema and policies.
- Atom owns authentication, sessions, credentials, tenant context, membership,
  persistence and API execution. Proton compiles the schema and Cedar rules
  into database migrations and authorized query plans. Keep one source of
  authorization semantics across the control plane and application data.
- Architecture, performance and quality matter more than backward
  compatibility. Breaking an API, a contract or the app format is fine when
  the result is better. Do not add shims, aliases or duplicate paths to keep
  old behavior alive. Say what breaks, and update the callers, example apps,
  contract files and docs in the same change.
- Target v2 behavior. Do not revive the v1 generic resource store, permission
  blocks or policy engine. Change tables with a new migration: Atom refuses
  to start when an applied one was edited.
- Start with [Apps with Proton](docs/content/docs/architecture/proton.mdx).
  Check the implementation and tests when an older document disagrees.

## V2 product goals

These are design requirements. Verify current support before describing a
feature as available.

### Application APIs and performance

- Provide fast authorized listing and full create, read, update and delete
  operations through **GraphQL**, **REST** and **MCP for agents**. Keep gRPC
  for its existing runtime integrations.
- Share operation semantics across the three interfaces. For the same actor,
  scope and inputs, test equivalent decisions, visible fields, ordering,
  pagination, totals and mutation effects. Track gaps explicitly.
- Design access checks and database work together. Avoid per-row queries,
  redundant policy evaluation and unbounded intermediate results. Measure
  read and write latency, query counts and throughput against a baseline
  when changing hot paths. Include denied operations and index maintenance.

### Agent identities

Treat agents as native principals alongside people and devices. Support
provisioning individual identities, securely issuing and distributing their
credentials, rotating and revoking them, and auditing each agent's actions.
Assign roles and grants independently. Agent kind or access to MCP confers
no implicit privilege. Apply the same tenant, policy and token rules as for
human callers. Keep the actual actor identifiable during delegated actions.

Test two agents with different rights on the same records. Include a denied
write, restricted list visibility, credential revocation and an attempted
cross-tenant operation. Exercise MCP with each agent's own credentials.

### Atom Studio and project creation

Provide an AI-assisted Atom project helper in Atom Studio
(`proton/apps/studio`, in a window from `proton/apps/desktop`). Proton is the
compiler, the prover under it; `studio` is its command line. Keep authoring separate
from the running Atom console and reuse the compiler and test tooling.

Studio is for one person on their own machine, with the agents they have. A
hosted product, for many people at once, can lead its users through the same
flow with pages of its own. When you work on Studio, keep that possible:

- Put steps, prompts, checks and states in `proton-engine` or
  `proton-harness`, not in a page or a request handler. Pages show them.
- Let the host say which agent and model is asked. Choosing one is a page of
  Studio's, never something the flow depends on.
- Take who someone is, where things are kept, comments and permissions from
  the host, as `Host` and `Source` of `@atom/canvas` do.
- Make what both show on screen a custom element without React, as
  `@atom/canvas` is. The React packages are for Studio and the console.
- Do not build anything for a hosted product before it is asked for.

The [roadmap](product-docs/roadmap/MASTER-PLAN.md#what-a-hosted-product-cannot-use-yet)
lists what falls short of this today.

1. Start from a new project and a natural-language description of the app,
   its tenancy model, records, actors and permitted operations.
2. Generate editable project inputs and code, including configuration,
   Cedar schema and policies, migrations, fixtures and executable tests.
3. Derive expected results from the stated requirements, including denials,
   visible rows and fields, and write effects. Run the compiler and tests
   and show expected versus actual outputs, diagnostics and reproducible
   commands. Clearly mark unexecuted cases. Never present generated
   expectations as observed test results.

## Git safety and attribution

- Before committing, show the proposed message and a concise summary of the
  staged changes, then ask for explicit approval. Editing permission covers
  file changes only. Leave unrelated work out of the commit.
- Before pushing, name the remote and branch and ask for separate explicit
  approval. These rules also apply to equivalent commands.
- Keep commit messages focused on the project. Omit assistant or automation
  references, generated-by text and AI attribution trailers.

## Stack

- **Language:** Rust (edition 2021)
- **HTTP framework:** Axum 0.7
- **APIs:** See `crates/atom-api/src/` for GraphQL, REST, app routes,
  MCP tools and gRPC services. Check operation coverage in each interface.
- **Database:** PostgreSQL or SQLite via sqlx 0.8.6, selected by `DATABASE_URL`. A query that both understand is written once, in `on_db!`, `on_pool!` or `on_tx!`; private per-domain adapters execute native SQL where they differ (dynamic `query`/`query_as`; the `macros` feature is enabled only for `migrate!` — query macros are not used, so no compile-time DB is required). SQLite uses persistent local storage and permits one Atom process per database.
- **Auth:** argon2 (password hashing); keyed HMAC-SHA256 under the deployment KEK for access-token and shared-key verification (argon2 fallback for access tokens without a KEK); **ES256** JWTs via `p256` with `kid` rotation + JWKS (tokens carry identity/session, never permissions)
- **PKI:** `rcgen`/`ring`/`ocsp`/`x509-parser` (certificate issuance, CSR, renewal, CRL, OCSP)
- **Runtime:** Tokio (full features)
- **Testing:** `cargo test`; DB-gated integration tests in `crates/atom/tests/it/` are `#[ignore]` and run in CI against Postgres with `--include-ignored`, one module at a time against a fresh database

## Project Layout

There are two Cargo workspaces. The root builds Atom and depends on
`proton-core` by path. Run Proton commands from `proton/`. Keep its compiler
free of I/O and its CLI, prover and Studio dependencies out of the server.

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
  atom-app/          — loads and migrates the app, builds access context, runs plans,
  │                     handles records, grants and token scopes on both databases
  │  operations.rs     runs the app's own code (`[operations]` in proton.toml) in one
  │                     transaction; `Operations::operation` is the one way to register it
  atom-js/           — runs the TypeScript of operations in QuickJS (feature `scripts`),
  │                     registered as a program's Rust functions are
  atom-domain/       — identity and tenancy, one crate because they call each other:
  │  auth.rs           token verification, Bearer/cookie extraction, AuthContext
  │  identity/         handlers, service (writes auth.login audit events), access
  │                     tokens, refresh tokens, repositories
  │  authz/            proton.rs: every decision asks Atom's app (Cedar rules,
  │                     compiled by proton-core); access.rs: who may ask the
  │                     check API on behalf of another subject
  │  admin/            the audit trail and expiring-credential listings
  │  tenants/, managed_by/, purge/
  atom-pki/          — certificate authorities, profiles, issuance, renewal, CRL/OCSP,
  │                     lifecycle, EST enrollment
  atom-files/        — files authorized through the app’s File model: upload/replace/delete/download,
  │                     sniffing, signed URLs, `/files` routes, the blob deletion worker
  atom-broker/       — broker auth: Atom serving FluxMQ's `broker.auth.v1.AuthService`
  │                     directly (off by default); Authenticate/Authorize over the
  │                     credential + PDP paths; the topic grammar is atom-core's broker_topic
  atom-api/          — the APIs:
  │  routes.rs         live router: GraphQL, gRPC, auth/session REST, custom endpoints,
  │                     JWKS, health/live, health/ready, cert artifacts (rate limit + CORS)
  │  app.rs            /app/* operations and tenant resolution
  │  app_graphql/      /app/graphql, made from the app's models: names.rs says what each
  │                     thing is called, types.rs makes the schema, read.rs and write.rs
  │                     turn a request into calls of app.rs
  │  console.rs        serves the web console's files (/console/, ATOM_UI_DIR)
  │  database.rs       the SQL console (/database, off unless ATOM_SQL_CONSOLE_ENABLED)
  │  graphql/          schema + per-domain resolvers (the live admin/API surface)
  │  rest/             REST routes for tenants, members, invitations, entities, credentials,
  │                     certificates, authorities, API endpoints, platform, checks; like their
  │                     resolvers they only call the services (atom-domain, atom-pki,
  │                     and in this crate api_endpoints/service.rs, platform.rs, checks.rs)
  │  grpc.rs           Tonic services: AuthService, AuthzService.Check, CertificateService
  │  mcp.rs            MCP server (`POST /mcp`, stateless Streamable HTTP, Bearer-only):
  │                     an app tool is a call of app.rs, any other a fixed GraphQL
  │                     document, with the caller's AuthContext, so each inherits
  │                     every gate/audit path
  │  platform.rs       audit, expiring credentials, platform roles, status, signing keys
  │  checks.rs         the check API (check, bulk, explain, authorized ids), gRPC's too
  │  health.rs, api_endpoints/
  atom/              — the binary:
     main.rs, runtime.rs  startup: config, DB, migrations, bootstrap, servers
     bootstrap.rs      optional idempotent YAML bootstrap (ATOM_BOOTSTRAP_FILE):
     │                  tenants, entities, credentials and platform roles
     contract_tests.rs  cross-crate contract tests (wire formats, schemas, enums)
     tests/it/         all integration tests, one binary (`cargo test --test it`)
migrations/          — Atom kernel migrations for PostgreSQL and migrations/sqlite/
proton/              — crates/proton-core, crates/proton-script (checks an app's TypeScript and makes it JavaScript, writes its types), crates/proton-z3, crates/proton-engine (what Proton and Studio do with a project, no UI code), crates/studio-cli (the `proton` command), crates/proton-server (its local HTTP API), crates/proton-harness (agent turns), apps/studio (its pages, React), apps/desktop (its window, Tauri)
ui/                  — Atom web console, a static app Atom serves at /console/ (also read ui/AGENTS.md)
packages/            — React components the console and Atom Studio share; one pnpm workspace with ui/
```

## Architecture Patterns

- Keep transport parsing and response mapping in handlers, shared operations
  and transaction ownership in services, policy compilation in Proton and
  database execution in adapters. Reuse the same operation from each API.
  Keep dependencies explicit. Check database round trips, allocations and
  lock duration when introducing a layer on a hot path.
- **AppState** is cheaply cloned (Arc internally via pool) and injected via Axum's `State` extractor.
- **Error handling:** `AppError` is the single error type across all layers. `db_err()` converts `RowNotFound` to `AppError::NotFound`. Postgres unique-violation (code 23505) maps to 409.

## App and authorization contracts

- `ATOM_APP_DIR` selects a complete app in place of the embedded
  `crates/atom-app/project/`. Never silently add default permits. Check
  `crates/atom-domain/src/authz/contract.rs` when adding control-plane actions.
  Missing requirements stop startup before migrations by default.
  Use `ATOM_APP_STRICT=false` for development with incomplete declarations.
  `ATOM_APP_WITHOUT` suppresses diagnostics for intentionally omitted features.
  Neither setting grants access.
- Use `atom-domain/src/authz/proton.rs` for control-plane decisions and
  `authz/access.rs` for permission to ask about another subject. Keep the
  requester and evaluated subject distinct. Share `atom-api/src/checks.rs`
  across transports. Callouts and authentication gates cannot grant an action
  the app denies.
- Default deny. A matching Cedar forbid overrides permits. Resolve current
  membership and roles online. JWTs identify sessions. Access-token
  `Model:action` scopes can only narrow access. Never cache a verdict.
- Use `atom-app` to execute Proton plans with their typed bindings and result
  columns. Keep row filtering and field visibility in the plan. Avoid loading
  unrestricted rows for per-record checks or filtering a page after LIMIT.
- Check update authorization on both the original and resulting record in one
  transaction. Reject moves between tenants. Preserve Atom-owned identity,
  credential and tenant lifecycle operations and config ownership guards.

## Tenant context

- **Multi-tenant apps** run every ordinary app action within one tenant.
  Carry it from the caller through authorization, SQL, grants and audit.
  Enforce this boundary independently of user filters.
- The Atom app loader requires `@tenant`. Preserve tenant enforcement in
  `app::tenant_of` and `checks::check_tenant` in atom-api, even when a
  deployment has only one tenant.
- Use the caller's home tenant when omitted. Reject a conflicting selection
  (HTTP 403). A global caller must name a tenant for a tenant-required model
  (HTTP 400 if missing). Resolve each bulk check independently. Never borrow
  another item's tenant or apply a delegated subject's home roles elsewhere.
- Omission never means all tenants. Preserve explicit platform operations,
  outside-tenant checks on optional references and global self-read through
  app check/explain. Policy and token restrictions still apply.
- Sharing needs `manage_access`. Validate recipients in the grant insert's
  snapshot. Accept active local principals, active global principals with
  active membership, or groups in the same tenant. Test foreign recipients,
  inactive membership and revocation.

## Query changes

- An optimization may change the work the database does. It must preserve
  visible rows and fields, ordering, cursor boundaries, limits and requested
  totals. Compare optimized and baseline plans against the evaluator where
  applicable. Include sparse matches, broad access, overlapping grants,
  denies, empty results and multiple tenants on both databases.
- Derive plans from the declared schema, policies and request. Keep optional
  trade-offs under app or query author control. Explain strategy selection,
  index requirements and fallbacks in Atom Studio's SQL explorer when
  changing planning behavior. Keep Studio and runtime on the same compiler.
- Measure representative distributions and report backend, cardinalities,
  indexes and plan evidence. Include both selective and tenant-wide reads.
  Keep benchmark-specific assumptions out of the compiler.

## Database, lifecycle and events

- Write a query that both databases understand once, in the domain's module,
  with `on_db!`, `on_pool!` or `on_tx!` (`atom-core/src/db/dispatch.rs`). Keep
  SQL that differs in private PostgreSQL and SQLite adapters. Use
  `db_err()` and the portable violation helpers in atom-core. Run
  `scripts/check-db-boundary.sh` for changes to repository boundaries.
  Keep authorized query generation in Proton.
- Add forward-only Atom migrations in `migrations/` and `migrations/sqlite/`
  with matching names. For app schema changes use `studio migrate` for both
  dialects and track snapshots. Update embedded migration lists in
  `crates/atom-app/src/lib.rs` for the default app. Check fresh and upgraded DBs.
- SQLite uses one process and serializes writers with `BEGIN IMMEDIATE`.
  Use built-ins for table, CHECK and index definitions. Include a WHERE in
  INSERT SELECT before ON CONFLICT. Increment revisions explicitly when
  RETURNING needs the new value because AFTER triggers run later.
- Keep every query inside an open transaction on that connection. Acquiring
  another can deadlock a pool of one. Read mutation results before commit.
  Use savepoints for retries that could abort a PostgreSQL transaction.
- Exclude tombstones from ordinary reads and respect tenant lifecycle.
  Preserve revocation on deletion. Restore only credentials revoked by the
  tenant deletion itself. Never revive revoked certificates or sessions.
  Restrict physical purge to eligible tombstones.
- For email changes keep session freshness, global-human and config ownership
  checks. Lock the entity then its canonical email, recheck the captured
  address and uniqueness, and consume the token atomically with the change.
  Invalidate stale recovery and verification tokens and revoke sessions.
  Password resets invalidate pending email changes. Keep OAuth linking
  serialized with changes to the same address.
- For mutations publishing events, enqueue the outbox row in the mutation's
  transaction through the appropriate commit helper in
  `crates/atom-platform/src/audit.rs`. Keep success events unique, skip
  membership no-ops and call `observe_error` only on failures. Outbox history
  must survive deletion of referenced objects. Persisted audit writes are
  best effort. Keep hot-path suppression and tracing separate from delivery.
- Use asynchronous file I/O during startup and request handling so timeouts
  can interrupt stalled operations.

## API Key Format

`atom_<32-hex-credential-id>_<64-hex-secret>`

The credential ID is embedded in the key for O(1) lookup without a full-table scan. The verifier is a keyed HMAC-SHA256 digest (`secret_lookup_hash`, KEK-keyed, constant-time compare; argon2 `secret_hash` fallback when no KEK); shown only once on creation.

## Rust Patterns & Conventions

### Error handling
- Use `?` for propagation throughout. At external boundaries (DB, JWT, argon2) convert with `.map_err(|e| AppError::...)` or `db_err()`.
- Never `unwrap()` in non-test code unless the invariant is truly compiler-provable. Use `expect("reason")` only when you can justify why it can't fail.
- `anyhow` is for `main` and startup code only. All library/handler code uses `AppError`.

### Enums and exhaustive matching
- Never use a `_` wildcard catch-all when matching on project enums (for example `EntityKind`). The compiler will catch unhandled variants when new ones are added — that's the point.
- Wildcard is acceptable only for third-party or `std` error/status types where exhaustiveness isn't a goal.

### Borrowing
- Prefer `&str` over `&String` and `&[T]` over `&Vec<T>` in function signatures unless you need ownership.
- Avoid `.clone()` in hot paths (request handling, PDP evaluation). Clone is fine at startup and in tests.

### Iterators over loops
- Prefer `.iter().filter().map().collect()` chains over `for` loops with `push`. Use `for` only when side effects or early returns make a chain unreadable.
- `.collect::<HashSet<_>>()` then `.into_iter().collect::<Vec<_>>()` is the idiomatic dedup pattern when order does not matter.

### Async
- Never call blocking I/O inside an async function without `tokio::task::spawn_blocking`. DB calls via sqlx are non-blocking by design.
- Fire-and-forget tasks (e.g. audit writes that don't need a result) can use `.await` inline — `tokio::spawn` is only warranted when the work must outlive the request or truly run concurrently.

### Derives — conventional ordering
```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
```
Order: `Debug`, `Clone`, `Copy` (if applicable), `PartialEq`, `Eq`, `Hash` (if applicable), then serde, then sqlx/axum traits.

### Tests

- Every feature needs focused tests. Cover normal behavior and relevant edge
  cases such as missing inputs, conflicting scope, revoked access, empty and
  boundary pages, concurrent updates and transaction rollback. Add regression
  cases for fixes.
- After major changes, routinely run representative end-to-end flows and
  performance comparisons. Prioritize authorization, storage, query planning
  and changes spanning APIs. For small iterations use focused tests. Full
  end-to-end and performance suites are optional per update. Report what ran,
  what was skipped and any unverified performance claims.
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

# Or Atom and its console together, reloading the console (:8090, :3000)
make run

# Type check only
cargo check

# Run unit tests (no DB required)
cargo test

# Run the DB-gated tests too (needs DATABASE_URL). The suites share one
# binary and one database, so run one module at a time against a fresh
# database, as CI does:
cargo test --test it m71_tenant_context:: -- --include-ignored --test-threads=1

# Compiler changes also need checks in the separate Proton workspace
(cd proton && cargo test -p proton-core && cargo fmt --check)

# Lint
cargo clippy -- -D warnings
cargo fmt --check

# Protobuf. The Rust bindings are NOT checked in — atom-proto's build.rs runs tonic-build on
# every compile into cargo's OUT_DIR, so editing a .proto and rebuilding is
# enough for code. `make proto` also regenerates apidocs/grpc-reference.md,
# which IS checked in and goes stale silently without it, and lints the protos
# Atom owns.
make proto
scripts/check-vendored-proto.sh   # vendored broker contract vs upstream
```

Environment variables: create `.env` in the repo root (gitignored) — `make db` copies `.env.example` there. Required: `DATABASE_URL`. Signing uses ES256 keys bootstrapped/loaded at startup — there is no `JWT_SECRET`. `ATOM_KEY_ENCRYPTION_KEY` is the single root AES-256-GCM key encrypting all recoverable secrets at rest (signing private keys and retrievable credential secrets such as shared keys); it is required to create shared keys, and also required whenever `ATOM_REFRESH_TOKENS_ENABLED=true` (opaque refresh tokens, off by default — see `docs/content/docs/authentication/jwt.mdx`).

Optional: `ADMIN_SECRET` — if set, bootstraps the admin entity's password on first boot.
Optional: `ADMIN_ENTITY_ID` — override the seeded admin UUID (default `00000000-0000-0000-0000-000000000001`).
Optional: `ATOM_BOOTSTRAP_FILE` — path to a YAML file (`crates/atom/src/bootstrap.rs`) applied idempotently after migrations for tenants, entities, credentials and platform roles. Drift fails startup.

For cross-layer changes exercise the affected suites, including `m59_app_list`,
`m60_app_grants`, `m66_check_api`, `m68_app_records`, `m70_app_updates` and
`m71_tenant_context` as relevant. Check the actual REST, GraphQL, MCP and gRPC
contracts for affected operations and update API docs and clients together.
Report which backend and suites ran. A default test run skips ignored tests.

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
operations or gRPC methods, and refuse the operation on a DENY.
Pattern is a Rust port of magistrala v0.14's `pkg/callout` + per-domain
middlewares.

- **Config-driven**, per-operation opt-in. `callouts.yaml` (loaded when
  `ATOM_CALLOUTS_FILE` is set) lists reusable HTTP or gRPC `endpoints:` and a
  set of `operations:` that opt in by GraphQL name (one entry
  covers GraphQL and REST) or fully-qualified method (gRPC). Kill-switch: `ATOM_CALLOUTS_ENABLED=false`.
  Env overrides per endpoint id: `ATOM_CALLOUT_<UPPER_ID>_URL`, `_ADDRESS`,
  `_TIMEOUT_MS`. See `callouts.example.yaml`.
- **Two transports, one wire shape.** HTTP (POST/GET, TLS + mTLS via reqwest)
  and gRPC (tonic client of `atom.v1.CalloutService/Check` — see
  `proto/atom/v1/callout.proto`). Both send the same canonical envelope
  (operation, request_id, time, actor, args, extra); GET flattens
  it to a query string for magistrala v0.14 parity.
- **Field selection.** Each operation entry has an `include:` list of
  dot-paths (`actor.entity_id`, `args.input.name`) — a whitelist. `extra:` is
  a static payload merged in from config. Independent of `include:`, a hard
  denylist strips keys named `key`, and keys whose names contain `secret` or
  `password` (`newPassword`), at any depth as a safety net; it covers the
  static `extra:` payload too. Operations whose arguments are secrets leave
  them out of their callout arguments (`refreshToken`,
  `acceptTenantInvitationToken`).
- **Chain semantics.** Multiple endpoints per operation run **sequentially,
  fail-fast** — all must ALLOW for the operation to proceed. First non-ALLOW
  short-circuits with the endpoint's reason. Transport error / timeout
  applies the per-endpoint `on_error:` policy (default `deny` — matches
  atom's default-deny invariant).
- For operations with a callout, run it before the protected operation.
  An allow continues through the normal authorization and data checks.
  Keep post-commit notifications in the event outbox.
- **Every operation asks for itself.** `operation::SHARED` in atom-domain
  lists all of them by GraphQL name; each one's service calls
  `operation::callout` first, with its arguments in GraphQL's shape (nulls
  left out), so GraphQL, REST and MCP ask the same question once, however a
  GraphQL document selects the field. A GraphQL document of several fields
  asks each field's callout as that field runs: mutations run in order, so
  fields before a denied one have committed, and the denied one fails alone
  with `FORBIDDEN`, like any other field error. A new operation asks in its
  service and goes in that list; `m29_callouts` checks both.
- For gRPC, check both `crates/atom-api/src/grpc.rs` and the shared service
  before adding a callout. Ensure the operation asks exactly once.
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
reach any extension hook at all). A callout denial is an `AppError::Denied`
like any other, so `gql_error` maps it to `FORBIDDEN`.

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

Examples include `atom_authz_decision_duration_seconds` (histogram, label `result`),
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

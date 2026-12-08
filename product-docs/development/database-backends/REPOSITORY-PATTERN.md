# Repository-per-domain pattern

Status: all production storage uses native PostgreSQL and SQLite adapters.
The domain repositories share business rules and transaction orchestration;
each private backend adapter owns the SQL it executes. There is no runtime
SQL translator or generic `db::query*` compatibility API.

Identical SQL can live once in a private domain-local `sql.rs`, as in certificate
profiles and signing keys. These modules contain only SQL text or SQL text
construction; concrete driver calls remain in `postgres.rs` and `sqlite.rs`.
Share the interpretation of typed storage rows in the domain module too: access
token ceiling rows become grants through one conversion, preserving tenant
boundaries and conditions for both backends. Keep backend-specific locking,
encoding and transaction behavior explicit rather than forcing it into a shared
query abstraction.

## Storage boundary

The initial SQLite implementation translated PostgreSQL statements at runtime.
That made a statement's actual SQLite behavior difficult to audit. The completed
repository migration replaces it with explicit SQL and typed domain operations
throughout identity, authorization, tenants, bootstrap, credentials, PKI,
audit, events, endpoints, object coordination, ownership, cleanup, and health.

`crates/atom-core/src/db/` now owns connection pools, transactions/savepoints, migrations,
SQLite runtime functions, and value codecs. It does not decide domain behavior
or rewrite SQL. `crates/atom/tests/it/common/db.rs` is a test-only fixture runner that requires
explicit SQL for both backends; `query_shared` supplies the same unchanged SQL
to both when a fixture needs no dialect differences. It is never linked into
the service.

## The contract shape

A domain repository is **the public functions of a module**, not a `trait`.
Callers import the domain module and call its operations with domain
input/result types (`CreateResource`, `Resource`, `ListResources`,
`ResourceList`, …) — never a driver row, a bind parameter, or a SQL string.
Concretely:

```text
crates/atom-domain/src/authz/resources/
    mod.rs       # the contract: create_resource_with_audit, get_resource,
                 # list_resources, list_resources_by_ids — plus validation
                 # and dispatch shared by both backends
    postgres.rs  # native PostgreSQL SQL for the same operations (private)
    sqlite.rs    # native SQLite SQL for the same operations (private)
```

`postgres.rs`/`sqlite.rs` are declared `mod`, not `pub mod` — Rust's own
privacy rules keep them reachable only from their own `mod.rs`, so nothing
outside the domain can reach into a specific backend's implementation.
`scripts/check-db-boundary.sh` enforces the wider rule this is part of: no
`sqlx::query*` or driver type outside `crates/atom-core/src/db/` or a domain's own
`postgres.rs`/`sqlite.rs`, and no domain's adapter files widened to `pub mod`.

This is deliberately **not** one trait per domain with two `impl` blocks. A
trait would need `Send + Sync` object-safety concessions or generic
monomorphization for no real benefit here: the dispatch is a single `match`
on the already-connected [`Database`]/[`DbTransaction`] enum (see below),
resolved once per call, not a pluggable strategy chosen at a boundary far
from the call site. Matching AGENTS.md's existing convention (exhaustive
`match` over enums, not `dyn` dispatch, used throughout the codebase already
for `Database`/`DbConn`/`DbTransaction`/`AuditOutcome`/…), a domain module's
public function is the whole contract:

```rust
pub async fn get_resource(pool: &Database, id: Uuid) -> Result<Resource, AppError> {
    match pool {
        Database::Postgres(pg_pool) => postgres::get(pg_pool, id).await,
        Database::Sqlite(db) => sqlite::get(&db.pool, id).await,
    }
}
```

`Database` (`enum { Postgres(PgPool), Sqlite(SqliteDb) }`) is already the
backend selector the whole codebase uses — built at startup from
`DATABASE_URL`'s scheme (`Database::connect`) and threaded through
`AppState`/`state.pool()`. No second selector type is introduced.

## The transaction / unit-of-work boundary

Unchanged from the existing facade, because it already provides exactly what
a repository-per-domain design needs, and per review request preserving it
is the point:

- `Database::begin()` returns a `DbTransaction<'static>`
  (`enum { Postgres(Transaction<'_, Postgres>), Sqlite(Transaction<'_, Sqlite>) }`),
  one transaction for every write an operation makes.
- `DbTransaction::begin()` opens a nested savepoint from an existing
  transaction (PKI issuance's serial-collision retry uses this) — untouched.
- The transactional outbox helpers in `crate::audit`
  (`commit_with_audit`, `commit_with_observation`, `observe_in_tx`) are
  backend-neutral already (they operate on `DbTransaction`, not a concrete
  driver type) and are the single place a mutation's outbox row and its
  commit happen together. A repository's write function takes the open
  transaction, inserts through its own backend's native SQL, and hands
  control back to the caller. An `_in_tx` operation or a backend operation
  borrowing a connection never commits the caller's transaction.
- Pool-taking convenience operations may open and finish their own complete
  transaction. Event-producing mutations finish through the shared audit or
  observation commit helpers; native SQLite operations such as invitation
  upsert and coordinated lock reads own their `BEGIN IMMEDIATE` transaction.
  A multi-step mutation (lock a tenant, insert, then commit with its outbox
  event) must share one transaction end to end, as
  `create_resource_with_audit` demonstrates below. Read the value to return
  before committing so a later read failure cannot misreport a committed write.
- Cross-domain locking helpers (`tenants::repo::lock_optional_active_tenant`,
  `lock_tenant_rows_in_order`, …) stay shared infrastructure, called by any
  domain's write path before it opens its own backend match — the review
  comment's "shared internal helpers... are fine" explicitly allows this,
  and duplicating tenant-locking SQL per domain would be exactly the kind of
  helper-per-SQL-statement interface the review is against.
- The canonical grant expansion (`subject_effective_grants`,
  `grant_scope_matches`) is consumed by the PDP, control-plane gates and
  listing readers through `crates/atom-domain/src/authz/sql/`: PostgreSQL calls the migrated
  function; SQLite uses one recursive SQL source and registered scope function.
  Neither grant expansion nor access-token ceiling SQL is copied per domain.

## Resource repository

`crates/atom-domain/src/authz/resources/` implements `create_resource_with_audit`,
`create_resource`, `get_resource`, `list_resources_by_ids`, and
`list_resources` — a read (`get_resource`, a point lookup), a harder read
(`list_resources`: a recursive CTE over group hierarchy, `jsonb`/JSON
containment, case-insensitive search, pagination) and the atomic multi-write
mutation the review asked to see proven (`create_resource_with_audit`: lock
the owning tenant, insert the row, then commit with its `resource.create`
outbox event in the same transaction — verified by
`crates/atom/tests/it/m26_audit_event_publishing.rs`'s
`resource_repository_rolls_back_when_outbox_insert_fails`, which fails the outbox
insert deliberately and asserts the resource insert rolled back with it, on
both backends).

Backend-specific SQL and encoding conventions used by the native adapters:

| Construct | PostgreSQL | SQLite |
| --- | --- | --- |
| Recursive group-hierarchy CTE | `WITH RECURSIVE ... $n::uuid` | same, drop the cast — SQLite's `WITH RECURSIVE` is unchanged from PostgreSQL's |
| Case-insensitive search | `ILIKE` | `LIKE` (ASCII case-insensitive by default in SQLite) |
| jsonb containment (`@>`) | native operator | `atom_json_contains(col, $n)`, one of the SQL functions already registered per connection (`crate::db::sqlite_functions`) for the whole SQLite backend |
| `id = ANY($1::uuid[])`, ordered by input order | native array operators + `array_position` | `id IN (SELECT unhex(value) FROM json_each($1))`, ordered by `NULLIF(instr($1, lower(hex(id))), 0)` — position in the JSON text is monotonic with array index because every element is the same fixed width; `crate::db::native::uuid_array_json` encodes the parameter |
| `NULLS LAST` | native | unchanged — SQLite has supported it natively since 3.30 (2019), below the bundled 3.46/3.47 |
| JSON parameter binding | bind `serde_json::Value` directly | bind `value.to_string()` (SQLite JSON columns are `TEXT`) |

`crate::db::native` is a shared low-level helper
(encoding a `&[Uuid]` as the same JSON-array-of-hex-strings format the rest
of the SQLite backend already uses for UUID arrays) — infrastructure, not a
query-building API, in line with the review's allowance for "shared internal
helpers... where they are useful."

## Adding or changing storage

1. Add a typed operation to the owning domain module. Keep authorization,
   validation, cache coordination, and transaction/outbox orchestration shared.
2. Implement native SQL in both private backend adapters. Accept a borrowed
   connection when the caller already owns a transaction; never acquire a
   second connection from the pool inside it.
3. Use the canonical grants and scope helpers in `crates/atom-domain/src/authz/sql/` for every
   subject-forward reader. SQLite's recursive grant expansion lives in one
   shared SQL source; do not copy it into each listing adapter.
4. Add a paired, forward-only migration if the schema changes. Existing applied
   migrations must not be edited.
5. Run the same behavior tests on both backends. Fixtures supply native SQL
   explicitly; PostgreSQL-only lock-observation tests must state why they skip
   SQLite. Run `scripts/check-db-boundary.sh` to enforce the boundary and schema
   parity.

The resource regressions cover ascending/descending name and timestamp order,
NULL placement, stable pagination, and rollback of the real resource mutation
when its transactional outbox insert fails.

## Object coordination

`crates/atom-domain/src/object_changes/` (batch commits, revisions, fenced leases) uses the same
repository pattern. Its additional backend-specific conventions are:

| Construct | PostgreSQL | SQLite |
| --- | --- | --- |
| Whole-row capture (`to_jsonb(o)`) for entity/resource rows | typed columns (`ObjectRow`) — the batch only reads six fields, so neither backend needs row JSON | same typed columns |
| Lease rows returned to clients | `to_jsonb(l)`, unchanged | typed `LeaseRow` converted to the same keys in Rust |
| Per-key advisory lock (`pg_advisory_xact_lock(hashtextextended(..))`) | native | none — `BEGIN IMMEDIATE` already serializes every writer |
| `FOR UPDATE` on the object row | native | dropped, for the same reason |
| `clock_timestamp() + make_interval(secs => $n)` | native | `atom_ts_add(now(), $n)`; timestamps are fixed-width UTC text, so expiry comparisons stay text comparisons |
| Conditional takeover upsert (`ON CONFLICT ... DO UPDATE ... WHERE`, `RETURNING`) | native | same statement — SQLite supports the target alias, the conditional `DO UPDATE`, and `RETURNING` (a skipped conflict returns no row on both) |
| Receipt JSON (`jsonb`) | bound/decoded as `serde_json::Value` | `TEXT`, serialized and parsed in the adapter |

**Revisions on SQLite.** PostgreSQL bumps `revision` in a BEFORE UPDATE
trigger by assigning to `NEW`. SQLite triggers cannot assign to `NEW`, so its
trigger bumps in AFTER UPDATE — and SQLite's `RETURNING` does not see changes
made by triggers. Any UPDATE that returns `revision` therefore sets
`revision = revision + 1` itself (redundant but harmless on PostgreSQL, whose
trigger computes the same value); the SQLite trigger's
`WHEN NEW.revision = OLD.revision` guard then skips its own bump. Updates that
do not return `revision` keep relying on the trigger. Any
entity or resource write that returns `revision` must keep this.

Three of its nine integration tests stay PostgreSQL-only because they
observe lock waits directly (`pg_stat_activity`, `FOR UPDATE NOWAIT`); SQLite
has no per-row wait to observe. The other six run on both backends.

//! Shared test fixtures for DB-gated integration tests.
//!
//! These tests require a reachable Postgres at `DATABASE_URL` and are
//! `#[ignore]` by default in each test file. Run with:
//!
//! ```bash
//! DATABASE_URL=postgres://... cargo test -- --ignored
//! ```
//!
//! Cache-invalidation tests additionally require a reachable Redis at
//! `ATOM_TEST_REDIS_URL`, following the same `#[ignore]` convention:
//!
//! ```bash
//! DATABASE_URL=postgres://... ATOM_TEST_REDIS_URL=redis://... cargo test -- --ignored
//! ```

#![allow(dead_code)]

pub mod db;
pub mod pki;

// PKI enums sit above the crates that also mount `db`, so they bind here.
mod pki_db_args {
    use super::db::arg::{enum_args, enum_text, Arg, ArgKind, DbArg};

    enum_args!(
        atom::certs::authority::AuthorityKind,
        atom::certs::authority::AuthorityStatus,
        atom::certs::authority::AuthorityKeyBackend,
    );
}

use atom::{cache::CacheClient, config::CacheConfig, db::Database};

/// Connect to the test database and run all migrations; see
/// [`atom_app::testing::database`]: the app's data-model migrations first,
/// then Atom's.
pub async fn pool() -> Database {
    atom_app::testing::database().await
}

/// Connect to the test Redis with `CacheConfig::default`'s production TTLs,
/// overriding only mode, namespace, and Redis URL. Deliberately *not*
/// shortened: every
/// invalidation-correctness test asserts immediately, with no sleep, so a
/// short TTL could only mask a missing invalidation as a pass.
///
/// Assumes Redis is flushed between test binaries (see the `run_one` helper
/// in `.github/workflows/rust.yml`) and explicitly initializes the resulting
/// empty namespace incarnation — entries keyed off fixed ids such as the
/// seeded admin's would otherwise outlive the database they describe.
pub async fn cache_client() -> CacheClient {
    let url = std::env::var("ATOM_TEST_REDIS_URL")
        .expect("ATOM_TEST_REDIS_URL must be set for cache-gated tests");
    let cfg = CacheConfig {
        mode: atom::config::CacheMode::Enabled,
        redis_url: url,
        namespace: "integration-tests".into(),
        initialize_namespace: true,
        // Keep correctness tests independent of transient hosted-runner
        // latency without weakening Atom's production cache deadlines.
        connect_timeout_ms: 5_000,
        op_timeout_ms: 1_000,
        ..CacheConfig::default()
    };
    CacheClient::connect(&cfg)
        .await
        .expect("connect to test redis")
}

/// Well-known seeded admin entity.
pub fn admin_id() -> uuid::Uuid {
    "00000000-0000-0000-0000-000000000001".parse().unwrap()
}

/// Well-known seeded admin role.
pub fn admin_role_id() -> uuid::Uuid {
    "00000000-0000-0000-0000-000000000002".parse().unwrap()
}

/// Make `subject` an active member of `tenant` holding its `admin` role:
/// what lets a caller manage the tenant and its callers under Atom's app
/// rules (`crates/atom-app/project`).
pub async fn make_tenant_admin(pool: &Database, subject: uuid::Uuid, tenant: uuid::Uuid) {
    db::query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles, status)
         SELECT $1, kind, $2, ARRAY['admin'], 'active' FROM principals WHERE id = $2
         ON CONFLICT (tenant_id, principal_id) DO UPDATE SET roles = ARRAY['admin'], status = 'active'",
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles, status)
         SELECT $1, kind, $2, json_array('admin'), 'active' FROM principals WHERE id = $2
         ON CONFLICT (tenant_id, principal_id) DO UPDATE SET roles = json_array('admin'), status = 'active'",
    )
    .bind(tenant)
    .bind(subject)
    .execute(pool)
    .await
    .expect("make a tenant admin");
}

/// Give `subject` Atom's platform role `atom-admin`, held outside any
/// tenant: it runs the platform and reaches every tenant and caller.
pub async fn make_platform_admin(pool: &Database, subject: uuid::Uuid) {
    db::query_shared(
        "INSERT INTO role_assignments (tenant_id, subject_kind, subject_id, role_id)
         VALUES (NULL, 'entity', $1, $2)",
    )
    .bind(subject)
    .bind(admin_role_id())
    .execute(pool)
    .await
    .expect("make a platform admin");
}

/// Make `subject` an active member of `tenant` holding no role: it reads the
/// tenant and what the app's rules give every member.
pub async fn make_tenant_member(pool: &Database, subject: uuid::Uuid, tenant: uuid::Uuid) {
    db::query_shared(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, status)
         SELECT $1, kind, $2, 'active' FROM principals WHERE id = $2
         ON CONFLICT (tenant_id, principal_id) DO UPDATE SET status = 'active'",
    )
    .bind(tenant)
    .bind(subject)
    .execute(pool)
    .await
    .expect("make a tenant member");
}

/// Atom's engine decides, rather than Proton, while the guard lives. For the
/// tests of the engine's own behaviour (runtime roles, groups, deny
/// policies, per-record policies), which go when the engine does.
#[must_use]
pub struct EngineDecides;

pub fn engine_decides() -> EngineDecides {
    atom::authz::proton::set_decisions(atom::config::Decisions::Atom);
    EngineDecides
}

impl Drop for EngineDecides {
    fn drop(&mut self) {
        atom::authz::proton::set_decisions(atom::config::Decisions::Proton);
    }
}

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

pub mod app;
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

/// Atom's database with an app of a module's own: Atom's project, its
/// migrations, and one more with `models`, one of which is `model`. The app is
/// the process's: such a module runs in one of its own, as `main.rs` says.
pub async fn pool_with(model: &str, models: &str, rules: &str) -> Database {
    static APP: std::sync::Once = std::sync::Once::new();
    APP.call_once(|| {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("app-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let atoms = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../atom-app/project");
        copy(&atoms, &dir);
        std::fs::write(dir.join("schema/own.cedarschema"), models).expect("models");
        std::fs::write(dir.join("schema/own.cedar"), rules).expect("rules");
        std::env::set_var(atom_app::APP_DIR, &dir);
        let app = atom_app::atom_project().unwrap_or_else(|e| panic!("{e}"));
        assert!(
            app.schema().models.contains_key(model),
            "run this module on its own: another app is loaded"
        );
        for folder in ["postgres", "sqlite"] {
            let dir = dir.join("migrations").join(folder);
            let at = dir.join("schema.json");
            let text = std::fs::read_to_string(&at).expect("snapshot");
            let mut snapshot: proton_core::migrate::Snapshot =
                serde_json::from_str(&text).expect("snapshot");
            let made: Vec<String> = (snapshot.behind(app.schema()).into_iter())
                .map(|change| change.sql)
                .collect();
            std::fs::write(dir.join("0100_own.sql"), made.join("\n")).expect("migration");
            snapshot.tables = proton_core::sql::tables(app.schema(), snapshot.dialect);
            snapshot.principal_view =
                proton_core::sql::principal_view(app.schema(), snapshot.dialect);
            std::fs::write(at, serde_json::to_string(&snapshot).unwrap()).expect("snapshot");
        }
    });
    pool().await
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
        "INSERT INTO platform_roles (principal_id, role) VALUES ($1, 'atom-admin') ON CONFLICT DO NOTHING",
    )
    .bind(subject)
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

/// The folder `from`, copied to `to`.
pub fn copy(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).expect("project folder");
    for entry in std::fs::read_dir(from).expect("read the example") {
        let path = entry.expect("entry").path();
        let to = to.join(path.file_name().expect("a name"));
        match path.is_dir() {
            true => copy(&path, &to),
            false => drop(std::fs::copy(&path, &to).expect("copy the example")),
        }
    }
}

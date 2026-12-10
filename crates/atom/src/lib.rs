//! Atom — identity and authorization service.
//!
//! Both the binary entry point (`src/main.rs`) and integration tests in
//! `tests/` consume this crate as a library. Module visibility mirrors the
//! historical `mod` layout from `main.rs`.

// The modules that moved to the lower crates are re-exported at their old
// paths, so `crate::config`, `atom::identity` and the rest read as before.
pub use atom_api::{api_endpoints, graphql, grpc, health, mcp, routes};
pub use atom_broker as broker_auth;
pub use atom_callout as callout;
pub use atom_core::{
    broker_topic, build_info, config, crypto, db, error, metrics, models, request_id, schema,
    shutdown,
};
pub use atom_domain::{
    auth, authz, guardrails, identity, managed_by, object_changes, platform_roles, protected_objects, purge,
    tenants,
};
pub use atom_files as files;
pub use atom_pki as certs;
pub use atom_platform::{audit, cache, events, http_server, keys, mail, rate_limit, state};
pub use atom_storage as storage;

pub mod app_move;
pub mod app_parity;
pub mod bootstrap;
#[cfg(test)]
mod contract_tests;
pub mod runtime;

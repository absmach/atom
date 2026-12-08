//! Atom — identity and authorization service.
//!
//! Both the binary entry point (`src/main.rs`) and integration tests in
//! `tests/` consume this crate as a library. Module visibility mirrors the
//! historical `mod` layout from `main.rs`.

// The modules that moved to the lower crates are re-exported at their old
// paths, so `crate::config`, `atom::identity` and the rest read as before.
pub use atom_callout as callout;
pub use atom_core::{
    broker_topic, build_info, config, crypto, db, error, metrics, models, request_id, schema,
    shutdown,
};
pub use atom_domain::{
    auth, authz, guardrails, identity, managed_by, object_changes, protected_objects, purge,
    tenants,
};
use atom_platform::connection_limit;
pub use atom_platform::{audit, cache, events, http_server, keys, mail, rate_limit, state};
pub use atom_storage as storage;

pub mod api_endpoints;
pub mod bootstrap;
pub mod broker_auth;
pub mod certs;
#[cfg(test)]
mod contract_tests;
pub mod files;
pub mod graphql;
pub mod grpc;
pub mod health;
pub mod mcp;
pub mod routes;
pub mod runtime;

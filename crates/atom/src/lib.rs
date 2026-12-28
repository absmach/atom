//! Atom — identity and authorization service.
//!
//! [`program::Atom`] is how a program of your own runs it, with the code of
//! its app's operations inside. The rest is open for the integration tests in
//! `tests/` and may change with any release.

// The modules that moved to the lower crates are re-exported at their old
// paths, so `crate::config`, `atom::identity` and the rest read as before.
pub use atom_api::{api_endpoints, database, graphql, grpc, health, mcp, routes, view_as};
pub use atom_broker as broker_auth;
pub use atom_callout as callout;
pub use atom_core::{
    broker_topic, build_info, config, crypto, db, error, metrics, models, request_id, shutdown,
};
pub use atom_domain::{
    admin, auth, authz, identity, managed_by, operation, platform_roles, purge, tenants,
};
pub use atom_files as files;
pub use atom_pki as certs;
pub use atom_platform::{audit, cache, events, http_server, keys, mail, rate_limit, state};
pub use atom_storage as storage;

pub mod bootstrap;
#[cfg(test)]
mod contract_tests;
pub mod program;
pub mod runtime;

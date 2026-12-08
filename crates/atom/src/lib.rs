//! Atom — identity and authorization service.
//!
//! Both the binary entry point (`src/main.rs`) and integration tests in
//! `tests/` consume this crate as a library. Module visibility mirrors the
//! historical `mod` layout from `main.rs`.

// The foundation lives in atom-core; it is re-exported at its old paths so
// `crate::config`, `atom::db` and the rest read the same from every crate.
pub use atom_core::{
    broker_topic, build_info, config, crypto, db, error, metrics, models, request_id, schema,
    shutdown,
};

pub mod api_endpoints;
pub mod audit;
pub mod auth;
pub mod authz;
pub mod bootstrap;
pub mod broker_auth;
pub mod cache;
pub mod callout;
pub mod certs;
#[cfg(test)]
mod contract_tests;
mod connection_limit;
pub mod events;
pub mod files;
pub mod graphql;
pub mod grpc;
pub mod guardrails;
pub mod health;
pub mod http_server;
pub mod identity;
pub mod keys;
pub mod mail;
pub mod managed_by;
pub mod mcp;
pub mod object_changes;
pub mod protected_objects;
pub mod purge;
pub mod rate_limit;
pub mod routes;
pub mod runtime;
pub mod state;
pub mod storage;
pub mod tenants;

#[cfg(test)]
extern crate self as atom;
#[cfg(test)]
#[path = "../tests/it/common/db.rs"]
pub(crate) mod test_db;

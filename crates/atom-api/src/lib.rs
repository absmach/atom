#![recursion_limit = "256"]
//! Atom's APIs: the HTTP router, GraphQL schema, gRPC services, MCP endpoint
//! and health checks, over the domain and feature crates below.

// Paths such as `crate::config` and `crate::state` read as they did when these
// modules lived in the `atom` crate.
use atom_broker as broker_auth;
use atom_core::{build_info, config, db, error, metrics, models, request_id, shutdown};
use atom_domain::{admin, auth, authz, identity, operation, platform_roles, tenants};
use atom_files as files;
use atom_pki as certs;
use atom_platform::{audit, cache, keys, rate_limit, state};

pub mod app;
pub mod app_graphql;
pub mod caller;
pub mod checks;
pub mod console;
pub mod database;
pub mod functions;
pub mod graphql;
pub mod grpc;
pub mod health;
pub mod jobs;
pub mod mcp;
pub mod oauth;
pub mod platform;
pub mod rest;
pub mod routes;
pub mod view_as;

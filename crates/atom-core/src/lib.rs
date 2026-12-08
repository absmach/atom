//! Atom's foundation: configuration, database access, errors, shared models
//! and the metrics façade. Nothing here depends on another Atom crate, so a
//! change above it never rebuilds it.

pub mod broker_topic;
pub mod build_info;
pub mod config;
pub mod crypto;
pub mod db;
pub mod error;
pub mod metrics;
pub mod models;
pub mod request_id;
pub mod schema;
pub mod shutdown;

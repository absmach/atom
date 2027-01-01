//! Atom's runtime services: the application state every handler receives, and
//! the audit log, cache, events, signing keys, mail and rate limits it holds.

// Paths such as `crate::config` and `crate::storage` read as they did when
// these modules lived in the `atom` crate.
use atom_callout as callout;
use atom_core::{config, crypto, db, error, metrics, models, shutdown};
use atom_storage as storage;

pub mod audit;
pub mod cache;
pub mod connection_limit;
pub mod events;
pub mod http_server;
pub mod keys;
pub mod mail;
pub mod outbound;
pub mod rate_limit;
pub mod state;

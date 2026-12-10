//! Atom's identity and tenancy domain: authentication and sessions,
//! identities, tenants and memberships, groups, and access to them. These stay
//! one crate because they call each other throughout.

// Paths such as `crate::config` and `crate::state` read as they did when these
// modules lived in the `atom` crate.
use atom_callout as callout;
use atom_core::{config, crypto, db, error, metrics, models, schema};
use atom_platform::{audit, cache, events, keys, mail, state};

pub mod auth;
pub mod authz;
pub mod guardrails;
pub mod identity;
pub mod managed_by;
pub mod object_changes;
pub mod platform_roles;
pub mod protected_objects;
pub mod purge;
pub mod tenants;

#[cfg(test)]
extern crate self as atom;
#[cfg(test)]
#[path = "../../atom/tests/it/common/db.rs"]
pub(crate) mod test_db;

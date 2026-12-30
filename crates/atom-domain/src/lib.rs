//! Atom's identity and tenancy domain: authentication and sessions,
//! identities, tenants and memberships, groups, and access to them. These stay
//! one crate because they call each other throughout.

// Paths such as `crate::config` and `crate::state` read as they did when these
// modules lived in the `atom` crate.
use atom_callout as callout;
use atom_core::{config, crypto, db, error, metrics, models};
use atom_platform::{audit, cache, keys, mail, state};

pub mod admin;
/// `$query` with the values of what the caller may read (`$within`, an
/// `Option<&atom_app::Readable>`) bound after its own.
macro_rules! bind_readable {
    ($query:expr, $within:expr) => {{
        let mut query = $query;
        for p in $within.map(atom_app::Readable::params).unwrap_or_default() {
            query = match p.clone() {
                atom_app::Param::Uuid(v) => query.bind(v),
                atom_app::Param::Bool(v) => query.bind(v),
                atom_app::Param::Int(v) => query.bind(v),
                atom_app::Param::Text(v) => query.bind(v),
                atom_app::Param::Json(v) => query.bind(v),
            };
        }
        query
    }};
}

pub mod auth;
pub mod authz;
pub mod identity;
pub mod managed_by;
pub mod oauth;
pub mod operation;
pub mod platform_roles;
pub mod purge;
pub mod tenants;
pub mod view_as;

#[cfg(test)]
extern crate self as atom;
#[cfg(test)]
#[path = "../../atom/tests/it/common/db.rs"]
pub(crate) mod test_db;

//! Atom PKI: certificate authorities, profiles, issuance and lifecycle, and
//! EST enrollment.

// Paths such as `crate::config` and `crate::state` read as they did when
// this code lived in the `atom` crate.
use atom_core::{config, crypto, db, error, metrics, models, shutdown};
use atom_domain::{auth, identity};
use atom_platform::{audit, connection_limit, events, rate_limit, state};

use crate::error::AppError;

pub mod authorities;
pub mod authority;
pub mod certificates;
pub mod enrollment;
pub mod http;
pub mod lifecycle;
pub mod pki_core;
pub mod profile;
pub mod repo;
pub mod service;

pub(crate) fn normalize_serial(serial_number: &str) -> Result<String, AppError> {
    let normalized = serial_number
        .chars()
        .filter(|ch| *ch != ':' && !ch.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect::<String>();
    if normalized.is_empty() || normalized.len() % 2 != 0 || hex::decode(&normalized).is_err() {
        return Err(AppError::bad_request("invalid certificate serial number"));
    }
    Ok(normalized)
}

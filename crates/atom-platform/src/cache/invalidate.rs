//! The single orchestration primitive every security-sensitive mutation goes
//! through: establish the barrier on the affected cache keys, run the
//! Postgres mutation, then clear the barrier — regardless of the mutation's
//! outcome. See `src/cache/mod.rs` for the consistency model this
//! implements.
//!
//! Callers determine *which* keys are affected (a single subject, or an
//! enumerated set — see `authz::repo::affected_subject_ids_for_role` /
//! `affected_subject_ids_for_group`) before calling this; the enumeration
//! itself is domain SQL and does not belong here.

use std::future::Future;

use super::{CacheCategory, CacheClient, CacheLease};
use crate::error::AppError;

/// Runs `mutate` guarded by a cache barrier on `keys`. With caching disabled
/// (`cache: None`) this is a pure passthrough to `mutate`, byte-identical to
/// not having a cache at all.
///
/// If establishing the barrier fails while caching is enabled, the mutation
/// is refused (`mutate` is never called) rather than committing a Postgres
/// change the cache cannot be told about — see the module-level consistency
/// model in `src/cache/mod.rs`.
pub async fn guarded_mutation<T, F, Fut>(
    cache: Option<&CacheClient>,
    category: CacheCategory,
    keys: &[String],
    mutate: F,
) -> Result<T, AppError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<T, AppError>>,
{
    let Some(cache) = cache else {
        return mutate().await;
    };

    let lease = cache.begin(category, keys).await?;
    let result = mutate().await;
    cache.end(lease).await;
    result
}

/// Establishes a barrier on every `(category, keys)` group, in order. Used by
/// callers that already hold an open `Transaction` across their own
/// lock/enumerate/mutate/commit sequence (so the barrier can't be established
/// via a `FnOnce` closure the way [`guarded_mutation`] does).
///
/// If a later group's barrier can't be established, cleanup is attempted for
/// every requested group. Exact-token cleanup is a no-op where BEGIN did not
/// execute, and prevents an ambiguous timeout from leaving an avoidable
/// permanent barrier. Pair with [`end_all`], called unconditionally after the
/// mutation regardless of outcome.
pub async fn begin_all(
    cache: &CacheClient,
    groups: &[(CacheCategory, &[String])],
) -> Result<Vec<CacheLease>, AppError> {
    let mut established = Vec::with_capacity(groups.len());
    for &(category, keys) in groups {
        match cache.begin(category, keys).await {
            Ok(lease) => established.push(lease),
            Err(err) => {
                for lease in established {
                    cache.end(lease).await;
                }
                return Err(err);
            }
        }
    }
    Ok(established)
}

/// Clears the barrier on every `(category, keys)` group established by a
/// prior [`begin_all`] call. Always best-effort, mirroring [`CacheClient::end`].
pub async fn end_all(cache: &CacheClient, leases: Vec<CacheLease>) {
    for lease in leases {
        cache.end(lease).await;
    }
}

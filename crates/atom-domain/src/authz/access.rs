//! Who may ask the check API on behalf of whom.

use crate::db::Database;
use uuid::Uuid;

use crate::{auth::AuthContext, authz::proton::Check, error::AppError};

pub async fn require_authz_check_access(
    pool: &Database,
    auth: &AuthContext,
    subject_id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<(), AppError> {
    if auth.entity_id == subject_id {
        return Ok(());
    }

    // On behalf of another subject: the tenant's `check_access`, or the
    // platform's.
    if let Some(tenant) = tenant_id {
        if crate::authz::proton::allowed(pool, auth, Check::tenant(auth, tenant, "check_access"))
            .await?
        {
            return Ok(());
        }
    }
    crate::authz::proton::require(pool, auth, Check::platform(auth, "check_access")).await
}

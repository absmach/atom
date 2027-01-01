//! Native tenant persistence; callers retain validation, transactions and events.
mod postgres;
mod sqlite;
use super::*;
use crate::db::{on_pool, on_tx};

pub(super) async fn verify_invitation_email(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    email: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query(
        r#"UPDATE entity_emails
           SET verified_at = COALESCE(verified_at, now()), updated_at = now()
           WHERE entity_id = $1 AND lower(email) = lower($2)
             AND deleted_at IS NULL"#,
    )
    .bind(entity_id)
    .bind(email)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected()))
}

pub(super) async fn email_by_entity(
    pool: &Database,
    entity_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    on_pool!(pool, email_by_entity(entity_id))
}

pub(super) async fn entity_by_email(
    pool: &Database,
    email: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_scalar::<_, Uuid>(
        r#"SELECT entity_id
           FROM entity_emails
           WHERE lower(email) = lower($1)
             AND verified_at IS NOT NULL
             AND deleted_at IS NULL"#,
    )
    .bind(email)
    .fetch_optional(pool)
    .await)
}

pub(super) async fn invitation_by_id(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    invitation_id: Uuid,
) -> Result<Option<InvitationRecord>, sqlx::Error> {
    on_tx!(tx, |conn, locking| {
        sqlx::query_as::<_, InvitationRecord>(&format!(
            r#"SELECT id, tenant_id, invitee_user_id, invitee_email, roles,
                  secret_hash, expires_at, accepted_at, rejected_at, revoked_at
           FROM tenant_invitations
           WHERE tenant_id = $1 AND id = $2
           {}"#,
            locking("FOR UPDATE")
        ))
        .bind(tenant_id)
        .bind(invitation_id)
        .fetch_optional(&mut *conn)
        .await
    })
}

pub(super) async fn invitation_for_invitee(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    invitee_user_id: Uuid,
) -> Result<Option<InvitationRecord>, sqlx::Error> {
    on_tx!(tx, |conn, locking| {
        sqlx::query_as::<_, InvitationRecord>(&format!(
            r#"SELECT ti.id, ti.tenant_id, ti.invitee_user_id, ti.invitee_email, ti.roles,
                  ti.secret_hash, ti.expires_at, ti.accepted_at,
                  ti.rejected_at, ti.revoked_at
           FROM tenant_invitations ti
           WHERE ti.tenant_id = $1
             AND (ti.invitee_user_id = $2
                  OR EXISTS (
                      SELECT 1 FROM entity_emails ee
                      WHERE ee.entity_id = $2 AND lower(ee.email) = lower(ti.invitee_email)
                        AND ee.verified_at IS NOT NULL AND ee.deleted_at IS NULL
                  ))
           ORDER BY ti.created_at DESC
           LIMIT 1
           {}"#,
            locking("FOR UPDATE")
        ))
        .bind(tenant_id)
        .bind(invitee_user_id)
        .fetch_optional(&mut *conn)
        .await
    })
}

pub(super) async fn revoke_invitation_by_id(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    invitation_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query(
        r#"UPDATE tenant_invitations
           SET revoked_at = now(), updated_at = now()
           WHERE tenant_id = $1 AND id = $2"#,
    )
    .bind(tenant_id)
    .bind(invitation_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected()))
}

pub(super) async fn reject_invitation(
    tx: &mut DbTransaction<'_>,
    invitation_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query(
        r#"UPDATE tenant_invitations
           SET rejected_at = now(), updated_at = now()
           WHERE id = $1"#,
    )
    .bind(invitation_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected()))
}

pub(super) async fn accept_invitation(
    tx: &mut DbTransaction<'_>,
    invitation_id: Uuid,
    invitee_user_id: Uuid,
) -> Result<Vec<String>, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query_scalar::<
        _,
        sqlx::types::Json<Vec<String>>,
    >(
        r#"UPDATE tenant_invitations
           SET invitee_user_id = $2,
               accepted_by = $2,
               accepted_at = now(),
               rejected_at = NULL,
               revoked_at = NULL,
               updated_at = now()
           WHERE id = $1
           RETURNING roles"#,
    )
    .bind(invitation_id)
    .bind(invitee_user_id)
    .fetch_one(&mut *conn)
    .await
    .map(|roles| roles.0))
}

/// The invitation `token_id`, locked for this transaction with `lock`.
pub(super) async fn invitation(
    tx: &mut DbTransaction<'_>,
    token_id: Uuid,
    lock: bool,
) -> Result<InvitationRecord, sqlx::Error> {
    on_tx!(tx, |conn, locking| {
        sqlx::query_as::<_, InvitationRecord>(&format!(
            r#"SELECT id, tenant_id, invitee_user_id, invitee_email, roles,
                  secret_hash, expires_at, accepted_at, rejected_at, revoked_at
           FROM tenant_invitations
           WHERE id = $1
           {}"#,
            if lock { locking("FOR UPDATE") } else { "" }
        ))
        .bind(token_id)
        .fetch_one(&mut *conn)
        .await
    })
}

/// The invitations to `tenant_id` that [`upsert_invitation`] replaces, locked:
/// those to the person, and those to the email.
pub(super) async fn invitations_to(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    invitee_user_id: Option<Uuid>,
    email: Option<&str>,
) -> Result<Vec<InvitationRecord>, sqlx::Error> {
    on_tx!(tx, |conn, locking| {
        sqlx::query_as::<_, InvitationRecord>(&format!(
            r#"SELECT id, tenant_id, invitee_user_id, invitee_email, roles,
                  secret_hash, expires_at, accepted_at, rejected_at, revoked_at
           FROM tenant_invitations
           WHERE tenant_id = $1
             AND (invitee_user_id = $2 OR lower(invitee_email) = lower($3))
           ORDER BY id
           {}"#,
            locking("FOR UPDATE")
        ))
        .bind(tenant_id)
        .bind(invitee_user_id)
        .bind(email)
        .fetch_all(&mut *conn)
        .await
    })
}

pub(super) async fn add_member(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query(
        r#"INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, status)
           SELECT $1, kind, $2, 'active' FROM principals WHERE id = $2
           ON CONFLICT (tenant_id, principal_id)
           DO UPDATE SET status = 'active'
           WHERE tenant_memberships.status IS DISTINCT FROM 'active'"#,
    )
    .bind(tenant_id)
    .bind(entity_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected()))
}

pub(super) async fn remove_member(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query(
        r#"DELETE FROM tenant_memberships
           WHERE tenant_id = $1
             AND principal_id = $2"#,
    )
    .bind(tenant_id)
    .bind(entity_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected()))
}

pub(super) async fn remove_member_groups(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, remove_member_groups(tenant_id, entity_id))
}

pub(super) async fn member_groups(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query_scalar::<_, Uuid>(
        r#"SELECT gm.group_id
           FROM principal_group_members gm
           JOIN principal_groups g ON g.id = gm.group_id
           WHERE g.tenant_id = $1 AND gm.entity_id = $2
           ORDER BY gm.group_id"#,
    )
    .bind(tenant_id)
    .bind(entity_id)
    .fetch_all(&mut *conn)
    .await)
}

pub(super) async fn count_assignable_entities(
    pool: &Database,
    tenant_id: Uuid,
    q: Option<String>,
) -> Result<i64, sqlx::Error> {
    on_pool!(pool, count_assignable_entities(tenant_id, q))
}

pub(super) async fn assignable_entities(
    pool: &Database,
    tenant_id: Uuid,
    q: Option<String>,
    limit: i64,
    offset: i64,
) -> Result<Vec<Entity>, sqlx::Error> {
    on_pool!(pool, assignable_entities(tenant_id, q, limit, offset))
}

pub(super) async fn count_members(
    pool: &Database,
    tenant_id: Uuid,
    q: Option<String>,
    id: Option<String>,
    status: Option<EntityStatus>,
) -> Result<i64, sqlx::Error> {
    on_pool!(pool, count_members(tenant_id, q, id, status))
}

pub(super) async fn members(
    pool: &Database,
    tenant_id: Uuid,
    q: Option<String>,
    limit: i64,
    offset: i64,
    id: Option<String>,
    status: Option<EntityStatus>,
) -> Result<Vec<Entity>, sqlx::Error> {
    on_pool!(pool, members(tenant_id, q, limit, offset, id, status))
}

pub(super) async fn count_user_invitations(
    pool: &Database,
    invitee_user_id: Uuid,
    state: Option<&str>,
) -> Result<i64, sqlx::Error> {
    on_pool!(pool, count_user_invitations(invitee_user_id, state))
}

pub(super) async fn user_invitations(
    pool: &Database,
    invitee_user_id: Uuid,
    limit: i64,
    offset: i64,
    state: Option<&str>,
) -> Result<Vec<TenantInvitation>, sqlx::Error> {
    on_pool!(
        pool,
        user_invitations(invitee_user_id, limit, offset, state)
    )
}

pub(super) async fn count_tenant_invitations(
    pool: &Database,
    tenant_id: Uuid,
    state: Option<&str>,
) -> Result<i64, sqlx::Error> {
    on_pool!(pool, count_tenant_invitations(tenant_id, state))
}

pub(super) async fn tenant_invitations(
    pool: &Database,
    tenant_id: Uuid,
    limit: i64,
    offset: i64,
    state: Option<&str>,
) -> Result<Vec<TenantInvitation>, sqlx::Error> {
    on_pool!(pool, tenant_invitations(tenant_id, limit, offset, state))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn upsert_invitation(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    invitee_user_id: Option<Uuid>,
    email: Option<String>,
    invited_by: Uuid,
    roles: &[String],
    token_hash: String,
    expires_at: DateTime<Utc>,
) -> Result<TenantInvitation, sqlx::Error> {
    on_tx!(
        tx,
        upsert_invitation(
            tenant_id,
            invitee_user_id,
            email,
            invited_by,
            roles,
            token_hash,
            expires_at
        )
    )
}

pub(super) async fn deactivate_sessions(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query(
        "UPDATE sessions SET revoked_at = now()
             WHERE revoked_at IS NULL
               AND entity_id IN (SELECT id FROM entities WHERE tenant_id = $1)",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected()))
}

pub(super) async fn change_status(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    status: &TenantStatus,
    actor_id: Option<Uuid>,
) -> Result<Tenant, sqlx::Error> {
    on_tx!(tx, change_status(id, status, actor_id))
}

pub(super) async fn purge_tenant(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<(Uuid, String)>, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query_as::<_, (Uuid, String)>(
        "DELETE FROM tenants
         WHERE id = $1 AND deleted_at IS NOT NULL
         RETURNING id, name",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await)
}

pub(super) async fn purge_authorities(
    tx: &mut DbTransaction<'_>,
    tenant_ids: &[Uuid],
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, purge_authorities(tenant_ids))
}

pub(super) async fn purge_pki_profiles(
    tx: &mut DbTransaction<'_>,
    tenant_ids: &[Uuid],
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, purge_pki_profiles(tenant_ids))
}

pub(super) async fn purge_rate_windows(
    tx: &mut DbTransaction<'_>,
    tenant_ids: &[Uuid],
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, purge_rate_windows(tenant_ids))
}

pub(super) async fn reactivate_credentials(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, reactivate_credentials(id))
}

pub(super) async fn credential_ids(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query_scalar::<_, Uuid>(
        r#"SELECT c.id
           FROM credentials c
           JOIN entities e ON c.entity_id = e.id
           WHERE e.tenant_id = $1
             AND e.deleted_at IS NULL
             AND c.status = 'revoked'
             AND c.kind <> 'certificate'
             AND c.metadata->>'revocation_reason' = 'tenant_deleted'"#,
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await)
}

pub(super) async fn restore(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    restored_by: Option<Uuid>,
) -> Result<Tenant, sqlx::Error> {
    on_tx!(tx, restore(id, restored_by))
}

pub(super) async fn revoke_sessions(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query(
        "UPDATE sessions SET revoked_at = now()
         WHERE revoked_at IS NULL
           AND entity_id IN (SELECT id FROM entities WHERE tenant_id = $1)",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected()))
}

pub(super) async fn revoke_credentials(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    actor_id: Option<Uuid>,
) -> Result<Vec<(Uuid, String, Option<Uuid>)>, sqlx::Error> {
    on_tx!(tx, revoke_credentials(id, actor_id))
}

pub(super) async fn soft_delete(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    deleted_by: Option<Uuid>,
) -> Result<Tenant, sqlx::Error> {
    on_tx!(tx, soft_delete(id, deleted_by))
}

pub(super) async fn session_ids(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query_scalar::<_, Uuid>(
        r#"SELECT id FROM sessions
           WHERE revoked_at IS NULL
             AND entity_id IN (SELECT id FROM entities WHERE tenant_id = $1)"#,
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await)
}

pub(super) async fn lock_live(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    on_tx!(tx, lock_live(id))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn update_tenant(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    req_name: Option<String>,
    alias_is_set: bool,
    alias: Option<String>,
    req_tags: Option<Vec<String>>,
    req_attributes: Option<serde_json::Value>,
    updated_by: Option<Uuid>,
) -> Result<Tenant, sqlx::Error> {
    on_tx!(
        tx,
        update_tenant(
            id,
            req_name,
            alias_is_set,
            alias,
            req_tags,
            req_attributes,
            updated_by
        )
    )
}

pub(super) async fn get_tenant(pool: &Database, id: Uuid) -> Result<Tenant, sqlx::Error> {
    on_pool!(pool, get_tenant(id))
}

/// Whether anybody but `entity_id` is a member of `tenant_id` with one of
/// `roles`, and can act.
pub(super) async fn others_hold(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    entity_id: Uuid,
    roles: &[String],
) -> Result<bool, sqlx::Error> {
    on_tx!(tx, others_hold(tenant_id, entity_id, roles))
}

pub(super) async fn insert_tenant(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    req_name: String,
    alias: Option<String>,
    req_tags: &[String],
    attrs: serde_json::Value,
    created_by: Option<Uuid>,
) -> Result<Tenant, sqlx::Error> {
    on_tx!(
        tx,
        insert_tenant(id, req_name, alias, req_tags, attrs, created_by)
    )
}

pub(super) async fn lock_existing(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    on_tx!(tx, lock_existing(tenant_id))
}

pub(super) async fn lock_active(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    on_tx!(tx, |conn, locking| {
        sqlx::query_scalar::<_, Uuid>(&format!(
            r#"SELECT id
           FROM tenants
           WHERE id = $1 AND status = 'active' AND deleted_at IS NULL
           {}"#,
            locking("FOR UPDATE")
        ))
        .bind(tenant_id)
        .fetch_optional(&mut *conn)
        .await
    })
}

pub(super) async fn list_tenants(
    tx: &mut DbTransaction<'_>,
    params: ListTenants,
    within: Option<&atom_app::Readable>,
) -> Result<TenantList, AppError> {
    on_tx!(tx, list_tenants(params, within))
}

/// The tenants `entity_id` is an active member of.
pub(super) async fn member_tenant_ids(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query_scalar(
        "SELECT tenant_id FROM tenant_memberships
         WHERE principal_id = $1 AND status = 'active'
         ORDER BY tenant_id",
    )
    .bind(entity_id)
    .fetch_all(&mut *conn)
    .await)
}

/// Active memberships in tenants, and of callers, that are not deleted.
pub(super) async fn memberships(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    entity_id: Option<Uuid>,
    limit: i64,
    offset: i64,
) -> Result<MembershipList, sqlx::Error> {
    let roles = match tx {
        DbTransaction::Postgres(_) => "to_jsonb(tm.roles)",
        DbTransaction::Sqlite(_, _) => "tm.roles",
    };
    // Only a filter that is given is in the query, so its index serves it.
    let filters = match (tenant_id, entity_id) {
        (Some(_), Some(_)) => "AND tm.tenant_id = $1 AND tm.principal_id = $2",
        (Some(_), None) => "AND tm.tenant_id = $1",
        (None, Some(_)) => "AND tm.principal_id = $1",
        (None, None) => "",
    };
    let given = [tenant_id, entity_id].into_iter().flatten();
    let from = format!(
        "FROM tenant_memberships tm
         JOIN tenants t ON t.id = tm.tenant_id AND t.deleted_at IS NULL
         JOIN entities e ON e.id = tm.principal_id AND e.deleted_at IS NULL
         WHERE tm.status = 'active' AND e.status = 'active' {filters}"
    );
    let page = format!(
        "SELECT tm.tenant_id, tm.principal_id AS entity_id, e.name, e.kind, {roles} AS roles {from}
         ORDER BY tm.tenant_id, tm.principal_id LIMIT {limit} OFFSET {offset}"
    );
    let count = format!("SELECT COUNT(*) {from}");
    on_tx!(tx, |conn| {
        let (mut items, mut total) = (sqlx::query_as(&page), sqlx::query_scalar(&count));
        for id in given {
            items = items.bind(id);
            total = total.bind(id);
        }
        let items = items.fetch_all(&mut *conn).await?;
        let total = total.fetch_one(&mut *conn).await?;
        Ok(MembershipList { items, total })
    })
}

/// The tenant whose alias is exactly `alias`, active or not.
pub(super) async fn id_by_alias(pool: &Database, alias: &str) -> Result<Option<Uuid>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_scalar(
        "SELECT id FROM tenants WHERE alias = $1 AND deleted_at IS NULL"
    )
    .bind(alias)
    .fetch_optional(pool)
    .await)
}

/// Set the roles `entity` holds in `tenant`, on its membership; how many
/// memberships changed (none when it already held exactly these).
pub(super) async fn set_member_roles(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    entity_id: Uuid,
    roles: &[String],
) -> Result<u64, sqlx::Error> {
    on_tx!(tx, set_member_roles(tenant_id, entity_id, roles))
}

/// The roles `entity` holds in `tenant` through an active membership; `None`
/// when it is not an active member.
pub(super) async fn member_roles(
    pool: &Database,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<Option<Vec<String>>, sqlx::Error> {
    on_pool!(pool, member_roles(tenant_id, entity_id))
}

/// [`member_roles`], inside `tx`, locking the membership.
pub(super) async fn member_roles_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<Option<Vec<String>>, sqlx::Error> {
    on_tx!(tx, member_roles_in_tx(tenant_id, entity_id))
}

fn tenant_order_by(order: TenantOrderField, dir: SortDir) -> &'static str {
    match (order, dir) {
        (TenantOrderField::CreatedAt, SortDir::Asc) => "created_at ASC, id ASC",
        (TenantOrderField::CreatedAt, SortDir::Desc) => "created_at DESC, id ASC",
        (TenantOrderField::UpdatedAt, SortDir::Asc) => "updated_at ASC NULLS LAST, id ASC",
        (TenantOrderField::UpdatedAt, SortDir::Desc) => "updated_at DESC NULLS LAST, id ASC",
        (TenantOrderField::Name, SortDir::Asc) => "lower(name) ASC, id ASC",
        (TenantOrderField::Name, SortDir::Desc) => "lower(name) DESC, id ASC",
        (TenantOrderField::Alias, SortDir::Asc) => "lower(alias) ASC NULLS LAST, id ASC",
        (TenantOrderField::Alias, SortDir::Desc) => "lower(alias) DESC NULLS LAST, id ASC",
        (TenantOrderField::Status, SortDir::Asc) => "status ASC, id ASC",
        (TenantOrderField::Status, SortDir::Desc) => "status DESC, id ASC",
    }
}

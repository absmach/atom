use super::*;
use sqlx::Row;

const TENANT_COLS: &str =
    "id, name, alias, status, tags, attributes, created_by, updated_by, deleted_at, deleted_by, created_at, updated_at, managed_by";
const INVITATION_COLS: &str =
    "ti.id, ti.tenant_id, ti.invitee_user_id, e.name AS invitee_name, ti.invitee_email, ti.invited_by,
     ti.role_id, r.name AS role_name, ti.accepted_at, ti.rejected_at,
     ti.revoked_at, ti.created_at, ti.updated_at";

pub(super) async fn verify_invitation_email(
    conn: &mut sqlx::SqliteConnection,
    entity_id: Uuid,
    email: &str,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"UPDATE entity_emails
           SET verified_at = COALESCE(verified_at, now()), updated_at = now()
           WHERE entity_id = $1 AND lower(email) = lower($2)
             AND deleted_at IS NULL"#,
    )
    .bind(entity_id)
    .bind(email)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn email_by_entity(
    pool: &sqlx::SqlitePool,
    entity_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar::<_, String>(
        r#"SELECT email FROM entity_emails WHERE entity_id = $1 AND deleted_at IS NULL"#,
    )
    .bind(entity_id)
    .fetch_optional(pool)
    .await
}

pub(super) async fn entity_by_email(
    pool: &sqlx::SqlitePool,
    email: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        r#"SELECT entity_id
           FROM entity_emails
           WHERE lower(email) = lower($1)
             AND verified_at IS NOT NULL
             AND deleted_at IS NULL"#,
    )
    .bind(email)
    .fetch_optional(pool)
    .await
}

pub(super) async fn invitation_by_id(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    invitation_id: Uuid,
) -> Result<Option<InvitationRecord>, sqlx::Error> {
    sqlx::query_as::<_, InvitationRecord>(
        r#"SELECT id, tenant_id, invitee_user_id, invitee_email, role_id,
                  secret_hash, expires_at, accepted_at, rejected_at, revoked_at
           FROM tenant_invitations
           WHERE tenant_id = $1 AND id = $2"#,
    )
    .bind(tenant_id)
    .bind(invitation_id)
    .fetch_optional(&mut *conn)
    .await
}

pub(super) async fn invitation_for_invitee(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    invitee_user_id: Uuid,
) -> Result<Option<InvitationRecord>, sqlx::Error> {
    sqlx::query_as::<_, InvitationRecord>(
        r#"SELECT ti.id, ti.tenant_id, ti.invitee_user_id, ti.invitee_email,
                  ti.role_id, ti.secret_hash, ti.expires_at, ti.accepted_at,
                  ti.rejected_at, ti.revoked_at
           FROM tenant_invitations ti
           WHERE ti.tenant_id = $1
             AND (ti.invitee_user_id = $2
                  OR EXISTS (
                      SELECT 1 FROM entity_emails ee
                      WHERE ee.entity_id = $2 AND lower(ee.email) = lower(ti.invitee_email)
                        AND ee.verified_at IS NOT NULL AND ee.deleted_at IS NULL
                  ))
           ORDER BY CASE
                        WHEN ti.accepted_at IS NULL
                         AND ti.rejected_at IS NULL
                         AND ti.revoked_at IS NULL
                        THEN 0 ELSE 1
                    END ASC,
                    ti.created_at DESC,
                    ti.id DESC
           LIMIT 1"#,
    )
    .bind(tenant_id)
    .bind(invitee_user_id)
    .fetch_optional(&mut *conn)
    .await
}

pub(super) async fn invitation_role_for_invitee(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    invitee_user_id: Uuid,
) -> Result<Option<Option<Uuid>>, sqlx::Error> {
    sqlx::query_scalar::<_, Option<Uuid>>(
        r#"SELECT ti.role_id
           FROM tenant_invitations ti
           WHERE ti.tenant_id = $1
             AND (ti.invitee_user_id = $2
                  OR EXISTS (
                      SELECT 1 FROM entity_emails ee
                      WHERE ee.entity_id = $2 AND lower(ee.email) = lower(ti.invitee_email)
                        AND ee.verified_at IS NOT NULL AND ee.deleted_at IS NULL
                  ))
           ORDER BY CASE
                        WHEN ti.accepted_at IS NULL
                         AND ti.rejected_at IS NULL
                         AND ti.revoked_at IS NULL
                        THEN 0 ELSE 1
                    END ASC,
                    ti.created_at DESC,
                    ti.id DESC
           LIMIT 1"#,
    )
    .bind(tenant_id)
    .bind(invitee_user_id)
    .fetch_optional(&mut *conn)
    .await
}

pub(super) async fn revoke_invitation_by_id(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    invitation_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"UPDATE tenant_invitations
           SET revoked_at = now(), updated_at = now()
           WHERE tenant_id = $1 AND id = $2"#,
    )
    .bind(tenant_id)
    .bind(invitation_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn revoke_invitation(
    conn: &mut sqlx::SqliteConnection,
    invitation_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"UPDATE tenant_invitations
           SET revoked_at = now(), updated_at = now()
           WHERE id = $1"#,
    )
    .bind(invitation_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn reject_invitation(
    conn: &mut sqlx::SqliteConnection,
    invitation_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"UPDATE tenant_invitations
           SET rejected_at = now(), updated_at = now()
           WHERE id = $1"#,
    )
    .bind(invitation_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn add_invited_member(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    invitee_user_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO tenant_memberships (tenant_id, entity_id, status)
           VALUES ($1, $2, 'active')
           ON CONFLICT (tenant_id, entity_id)
           DO UPDATE SET status = 'active'"#,
    )
    .bind(tenant_id)
    .bind(invitee_user_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn accept_invitation(
    conn: &mut sqlx::SqliteConnection,
    invitation_id: Uuid,
    invitee_user_id: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Option<Uuid>>(
        r#"UPDATE tenant_invitations
           SET invitee_user_id = $2,
               accepted_by = $2,
               accepted_at = now(),
               rejected_at = NULL,
               revoked_at = NULL,
               updated_at = now()
           WHERE id = $1
           RETURNING role_id"#,
    )
    .bind(invitation_id)
    .bind(invitee_user_id)
    .fetch_one(&mut *conn)
    .await
}

pub(super) async fn accept_token(
    conn: &mut sqlx::SqliteConnection,
    invitation_id: Uuid,
    actor_id: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Option<Uuid>>(
        r#"UPDATE tenant_invitations
           SET invitee_user_id = $2,
               accepted_by = $2,
               accepted_at = now(),
               rejected_at = NULL,
               revoked_at = NULL,
               updated_at = now()
           WHERE id = $1
           RETURNING role_id"#,
    )
    .bind(invitation_id)
    .bind(actor_id)
    .fetch_one(&mut *conn)
    .await
}

pub(super) async fn invitation_lock_targets(
    conn: &mut sqlx::SqliteConnection,
    token_id: Uuid,
) -> Result<(Uuid, Option<Uuid>), sqlx::Error> {
    sqlx::query_as::<_, (Uuid, Option<Uuid>)>(
        r#"SELECT tenant_id, role_id
           FROM tenant_invitations
           WHERE id = $1"#,
    )
    .bind(token_id)
    .fetch_one(&mut *conn)
    .await
}

pub(super) async fn lock_invitation(
    conn: &mut sqlx::SqliteConnection,
    token_id: Uuid,
) -> Result<InvitationRecord, sqlx::Error> {
    sqlx::query_as::<_, InvitationRecord>(
        r#"SELECT id, tenant_id, invitee_user_id, invitee_email, role_id,
                  secret_hash, expires_at, accepted_at, rejected_at, revoked_at
           FROM tenant_invitations
           WHERE id = $1"#,
    )
    .bind(token_id)
    .fetch_one(&mut *conn)
    .await
}

pub(super) async fn add_member(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO tenant_memberships (tenant_id, entity_id, status)
           VALUES ($1, $2, 'active')
           ON CONFLICT (tenant_id, entity_id)
           DO UPDATE SET status = 'active'
           WHERE tenant_memberships.status IS DISTINCT FROM 'active'"#,
    )
    .bind(tenant_id)
    .bind(entity_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn default_member_role_ids(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        r#"SELECT role_id
           FROM tenant_default_member_roles
           WHERE tenant_id = $1
           ORDER BY role_id"#,
    )
    .bind(tenant_id)
    .fetch_all(&mut *conn)
    .await
}

pub(super) async fn remove_member(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"DELETE FROM tenant_memberships
           WHERE tenant_id = $1
             AND entity_id = $2"#,
    )
    .bind(tenant_id)
    .bind(entity_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn remove_member_assignments(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"DELETE FROM role_assignments
           WHERE tenant_id = $1
             AND subject_kind = 'entity'
             AND subject_id = $2"#,
    )
    .bind(tenant_id)
    .bind(entity_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn remove_member_groups(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(r#"DELETE FROM principal_group_members AS gm WHERE EXISTS (SELECT 1 FROM principal_groups g WHERE gm.group_id = g.id
             AND g.tenant_id = $1
             AND gm.entity_id = $2)"#).bind(tenant_id).bind(entity_id).execute(&mut *conn).await.map(|result| result.rows_affected())
}

pub(super) async fn member_assignments(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        r#"SELECT id FROM role_assignments
           WHERE tenant_id = $1
             AND subject_kind = 'entity'
             AND subject_id = $2
           ORDER BY id"#,
    )
    .bind(tenant_id)
    .bind(entity_id)
    .fetch_all(&mut *conn)
    .await
}

pub(super) async fn member_groups(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        r#"SELECT gm.group_id
           FROM principal_group_members gm
           JOIN principal_groups g ON g.id = gm.group_id
           WHERE g.tenant_id = $1 AND gm.entity_id = $2
           ORDER BY gm.group_id"#,
    )
    .bind(tenant_id)
    .bind(entity_id)
    .fetch_all(&mut *conn)
    .await
}

pub(super) async fn count_assignable_entities(
    pool: &sqlx::SqlitePool,
    tenant_id: Uuid,
    q: Option<String>,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, i64>(
        r#"SELECT COUNT(*)
           FROM entities e
           WHERE e.kind = 'human'
             AND e.status = 'active'
             AND e.deleted_at IS NULL
             AND ($2 IS NULL OR e.name LIKE $2 OR atom_text(e.attributes) LIKE $2)
             AND NOT EXISTS (
                 SELECT 1
                 FROM tenant_memberships tm
                 WHERE tm.tenant_id = $1
                   AND tm.entity_id = e.id
                   AND tm.status = 'active'
             )"#,
    )
    .bind(tenant_id)
    .bind(q)
    .fetch_one(pool)
    .await
}

pub(super) async fn assignable_entities(
    pool: &sqlx::SqlitePool,
    tenant_id: Uuid,
    q: Option<String>,
    limit: i64,
    offset: i64,
) -> Result<Vec<Entity>, sqlx::Error> {
    sqlx::query_as::<_, Entity>(
        r#"SELECT e.id, e.kind, e.name, e.alias, e.external_id, e.tenant_id, e.profile_id,
                  e.profile_version_id, e.status, e.attributes, e.deleted_at, e.deleted_by,
                  e.created_at, e.updated_at, e.managed_by, e.revision
           FROM entities e
           WHERE e.kind = 'human'
             AND e.status = 'active'
             AND e.deleted_at IS NULL
             AND ($2 IS NULL OR e.name LIKE $2 OR atom_text(e.attributes) LIKE $2)
             AND NOT EXISTS (
                 SELECT 1
                 FROM tenant_memberships tm
                 WHERE tm.tenant_id = $1
                   AND tm.entity_id = e.id
                   AND tm.status = 'active'
             )
           ORDER BY e.created_at DESC
           LIMIT $3 OFFSET $4"#,
    )
    .bind(tenant_id)
    .bind(q)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
}

pub(super) async fn count_members(
    pool: &sqlx::SqlitePool,
    tenant_id: Uuid,
    q: Option<String>,
    id: Option<String>,
    status: Option<EntityStatus>,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, i64>(
        r#"SELECT COUNT(*)
           FROM tenant_memberships tm
           JOIN entities e ON e.id = tm.entity_id
           WHERE tm.tenant_id = $1
             AND tm.status = 'active'
             AND e.deleted_at IS NULL
             AND e.kind = 'human'
             AND ($2 IS NULL OR e.name LIKE $2 OR atom_text(e.attributes) LIKE $2)
             AND ($3 IS NULL OR atom_text(e.id) LIKE $3)
             AND ($4 IS NULL OR atom_text(e.status) = $4)"#,
    )
    .bind(tenant_id)
    .bind(q)
    .bind(id)
    .bind(status)
    .fetch_one(pool)
    .await
}

pub(super) async fn members(
    pool: &sqlx::SqlitePool,
    tenant_id: Uuid,
    q: Option<String>,
    limit: i64,
    offset: i64,
    id: Option<String>,
    status: Option<EntityStatus>,
) -> Result<Vec<Entity>, sqlx::Error> {
    sqlx::query_as::<_, Entity>(
        r#"SELECT e.id, e.kind, e.name, e.alias, e.external_id, e.tenant_id, e.profile_id,
                  e.profile_version_id, e.status, e.attributes, e.deleted_at, e.deleted_by,
                  e.created_at, e.updated_at, e.managed_by, e.revision
           FROM tenant_memberships tm
           JOIN entities e ON e.id = tm.entity_id
           WHERE tm.tenant_id = $1
             AND tm.status = 'active'
             AND e.deleted_at IS NULL
             AND e.kind = 'human'
             AND ($2 IS NULL OR e.name LIKE $2 OR atom_text(e.attributes) LIKE $2)
             AND ($5 IS NULL OR atom_text(e.id) LIKE $5)
             AND ($6 IS NULL OR atom_text(e.status) = $6)
           ORDER BY e.created_at DESC
           LIMIT $3 OFFSET $4"#,
    )
    .bind(tenant_id)
    .bind(q)
    .bind(limit)
    .bind(offset)
    .bind(id)
    .bind(status)
    .fetch_all(pool)
    .await
}

pub(super) async fn count_user_invitations(
    pool: &sqlx::SqlitePool,
    invitee_user_id: Uuid,
    state: Option<&str>,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, i64>(r#"SELECT COUNT(*) FROM tenant_invitations ti
           WHERE (
               ti.invitee_user_id = $1
               OR EXISTS (
                   SELECT 1 FROM entity_emails ee
                   WHERE ee.entity_id = $1 AND lower(ee.email) = lower(ti.invitee_email)
                     AND ee.verified_at IS NOT NULL AND ee.deleted_at IS NULL
               )
           )
             AND (
               $2 IS NULL
               OR ($2 = 'pending' AND ti.accepted_at IS NULL AND ti.rejected_at IS NULL AND ti.revoked_at IS NULL
                   AND (ti.expires_at IS NULL OR ti.expires_at >= now()))
               OR ($2 = 'accepted' AND ti.accepted_at IS NOT NULL)
               OR ($2 = 'rejected' AND ti.rejected_at IS NOT NULL)
               OR ($2 = 'revoked' AND ti.revoked_at IS NOT NULL)
             )"#).bind(invitee_user_id).bind(state).fetch_one(pool).await
}

pub(super) async fn user_invitations(
    pool: &sqlx::SqlitePool,
    invitee_user_id: Uuid,
    limit: i64,
    offset: i64,
    state: Option<&str>,
) -> Result<Vec<TenantInvitation>, sqlx::Error> {
    sqlx::query_as::<_, TenantInvitation>(r#"SELECT ti.id, ti.tenant_id, ti.invitee_user_id, e.name AS invitee_name, ti.invitee_email, ti.invited_by,
                  ti.role_id, r.name AS role_name, ti.accepted_at, ti.rejected_at,
                  ti.revoked_at, ti.created_at, ti.updated_at
           FROM tenant_invitations ti
           LEFT JOIN roles r ON r.id = ti.role_id
           LEFT JOIN entities e ON e.id = ti.invitee_user_id AND e.deleted_at IS NULL
           WHERE (
               ti.invitee_user_id = $1
               OR EXISTS (
                   SELECT 1 FROM entity_emails ee
                   WHERE ee.entity_id = $1 AND lower(ee.email) = lower(ti.invitee_email)
                     AND ee.verified_at IS NOT NULL AND ee.deleted_at IS NULL
               )
           )
             AND (
               $4 IS NULL
               OR ($4 = 'pending' AND ti.accepted_at IS NULL AND ti.rejected_at IS NULL AND ti.revoked_at IS NULL
                   AND (ti.expires_at IS NULL OR ti.expires_at >= now()))
               OR ($4 = 'accepted' AND ti.accepted_at IS NOT NULL)
               OR ($4 = 'rejected' AND ti.rejected_at IS NOT NULL)
               OR ($4 = 'revoked' AND ti.revoked_at IS NOT NULL)
             )
           ORDER BY ti.created_at DESC
           LIMIT $2 OFFSET $3"#).bind(invitee_user_id).bind(limit).bind(offset).bind(state).fetch_all(pool).await
}

pub(super) async fn count_tenant_invitations(
    pool: &sqlx::SqlitePool,
    tenant_id: Uuid,
    state: Option<&str>,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, i64>(r#"SELECT COUNT(*) FROM tenant_invitations ti
           WHERE ti.tenant_id = $1
             AND (
               $2 IS NULL
               OR ($2 = 'pending' AND ti.accepted_at IS NULL AND ti.rejected_at IS NULL AND ti.revoked_at IS NULL
                   AND (ti.expires_at IS NULL OR ti.expires_at >= now()))
               OR ($2 = 'accepted' AND ti.accepted_at IS NOT NULL)
               OR ($2 = 'rejected' AND ti.rejected_at IS NOT NULL)
               OR ($2 = 'revoked' AND ti.revoked_at IS NOT NULL)
             )"#).bind(tenant_id).bind(state).fetch_one(pool).await
}

pub(super) async fn tenant_invitations(
    pool: &sqlx::SqlitePool,
    tenant_id: Uuid,
    limit: i64,
    offset: i64,
    state: Option<&str>,
) -> Result<Vec<TenantInvitation>, sqlx::Error> {
    sqlx::query_as::<_, TenantInvitation>(r#"SELECT ti.id, ti.tenant_id, ti.invitee_user_id, e.name AS invitee_name, ti.invitee_email, ti.invited_by,
                  ti.role_id, r.name AS role_name, ti.accepted_at, ti.rejected_at,
                  ti.revoked_at, ti.created_at, ti.updated_at
           FROM tenant_invitations ti
           LEFT JOIN roles r ON r.id = ti.role_id
           LEFT JOIN entities e ON e.id = ti.invitee_user_id AND e.deleted_at IS NULL
           WHERE ti.tenant_id = $1
             AND (
               $4 IS NULL
               OR ($4 = 'pending' AND ti.accepted_at IS NULL AND ti.rejected_at IS NULL AND ti.revoked_at IS NULL
                   AND (ti.expires_at IS NULL OR ti.expires_at >= now()))
               OR ($4 = 'accepted' AND ti.accepted_at IS NOT NULL)
               OR ($4 = 'rejected' AND ti.rejected_at IS NOT NULL)
               OR ($4 = 'revoked' AND ti.revoked_at IS NOT NULL)
             )
           ORDER BY ti.created_at DESC
           LIMIT $2 OFFSET $3"#).bind(tenant_id).bind(limit).bind(offset).bind(state).fetch_all(pool).await
}

pub(super) async fn is_active_tenant_member(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar::<_, bool>(
        r#"SELECT EXISTS (
               SELECT 1
               FROM tenant_memberships
               WHERE tenant_id = $1
                 AND entity_id = $2
                 AND status = 'active'
           )"#,
    )
    .bind(tenant_id)
    .bind(entity_id)
    .fetch_one(&mut *conn)
    .await
}

pub(super) async fn matching_invitations(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    invitee_user_id: Option<Uuid>,
    email: Option<&str>,
) -> Result<Vec<InvitationRecord>, sqlx::Error> {
    sqlx::query_as::<_, InvitationRecord>(
        r#"SELECT id, tenant_id, invitee_user_id, invitee_email, role_id,
                  secret_hash, expires_at, accepted_at, rejected_at, revoked_at
           FROM tenant_invitations
           WHERE tenant_id = $1
             AND (($2 IS NOT NULL AND invitee_user_id = $2)
                  OR ($3 IS NOT NULL AND lower(invitee_email) = lower($3)))
           ORDER BY created_at DESC, id ASC"#,
    )
    .bind(tenant_id)
    .bind(invitee_user_id)
    .bind(email)
    .fetch_all(&mut *conn)
    .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn resend_invitation(
    conn: &mut sqlx::SqliteConnection,
    invitation_id: Uuid,
    tenant_id: Uuid,
    invitee_user_id: Option<Uuid>,
    email: Option<String>,
    invited_by: Uuid,
    role_id: Option<Uuid>,
    token_hash: String,
    expires_at: DateTime<Utc>,
) -> Result<TenantInvitation, sqlx::Error> {
    let updated_id = sqlx::query_scalar::<_, Uuid>(
        r#"UPDATE tenant_invitations
           SET invitee_user_id = COALESCE($3, invitee_user_id),
               invitee_email = COALESCE($4, invitee_email),
               invited_by = $5,
               role_id = $6,
               secret_hash = $7,
               expires_at = $8,
               updated_at = now()
           WHERE id = $1
             AND tenant_id = $2
             AND accepted_at IS NULL
             AND rejected_at IS NULL
             AND revoked_at IS NULL
           RETURNING id"#,
    )
    .bind(invitation_id)
    .bind(tenant_id)
    .bind(invitee_user_id)
    .bind(email)
    .bind(invited_by)
    .bind(role_id)
    .bind(token_hash)
    .bind(expires_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .fetch_one(&mut *conn)
    .await?;

    fetch_invitation(&mut *conn, updated_id).await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn insert_invitation(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
    invitee_user_id: Option<Uuid>,
    email: Option<String>,
    invited_by: Uuid,
    role_id: Option<Uuid>,
    token_hash: String,
    expires_at: DateTime<Utc>,
) -> Result<TenantInvitation, sqlx::Error> {
    let id = sqlx::query_scalar::<_, Uuid>(
        r#"INSERT INTO tenant_invitations
                       (tenant_id, invitee_user_id, invitee_email, invited_by, role_id,
                        secret_hash, expires_at, rejected_at, revoked_at, updated_at)
                   VALUES ($1, $2, $3, $4, $5, $6, $7, NULL, NULL, now())
                   RETURNING id"#,
    )
    .bind(tenant_id)
    .bind(invitee_user_id)
    .bind(email)
    .bind(invited_by)
    .bind(role_id)
    .bind(token_hash)
    .bind(expires_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .fetch_one(&mut *conn)
    .await?;

    fetch_invitation(&mut *conn, id).await
}

async fn fetch_invitation(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<TenantInvitation, sqlx::Error> {
    sqlx::query_as::<_, TenantInvitation>(&format!(
        "SELECT {INVITATION_COLS} \
         FROM tenant_invitations ti \
         LEFT JOIN roles r ON r.id = ti.role_id \
         LEFT JOIN entities e ON e.id = ti.invitee_user_id AND e.deleted_at IS NULL \
         WHERE ti.id = $1"
    ))
    .bind(id)
    .fetch_one(&mut *conn)
    .await
}

pub(super) async fn deactivate_sessions(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        "UPDATE sessions SET revoked_at = now()
             WHERE revoked_at IS NULL
               AND entity_id IN (SELECT id FROM entities WHERE tenant_id = $1)",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn change_status(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    status: &TenantStatus,
    actor_id: Option<Uuid>,
) -> Result<Tenant, sqlx::Error> {
    sqlx::query_as::<_, Tenant>(&format!(
        r#"UPDATE tenants
           SET status = $2, updated_by = $3, updated_at = now()
           WHERE id = $1 AND deleted_at IS NULL
           RETURNING {TENANT_COLS}"#,
    ))
    .bind(id)
    .bind(status)
    .bind(actor_id)
    .fetch_one(&mut *conn)
    .await
}

pub(super) async fn purge_tenant(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Option<(Uuid, String)>, sqlx::Error> {
    sqlx::query_as::<_, (Uuid, String)>(
        "DELETE FROM tenants
         WHERE id = $1 AND deleted_at IS NOT NULL
         RETURNING id, name",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
}

pub(super) async fn purge_authorities(
    conn: &mut sqlx::SqliteConnection,
    tenant_ids: &[Uuid],
) -> Result<u64, sqlx::Error> {
    sqlx::query(r#"DELETE FROM pki_authorities WHERE tenant_id IN (SELECT unhex(value) FROM json_each($1))"#).bind(crate::db::native::uuid_array_json(tenant_ids)).execute(&mut *conn).await.map(|result| result.rows_affected())
}

pub(super) async fn purge_pki_profiles(
    conn: &mut sqlx::SqliteConnection,
    tenant_ids: &[Uuid],
) -> Result<u64, sqlx::Error> {
    sqlx::query(r#"DELETE FROM credentials
           WHERE issuer_id IN (
               SELECT id FROM pki_authorities WHERE tenant_id IN (SELECT unhex(value) FROM json_each($1))
           )"#).bind(crate::db::native::uuid_array_json(tenant_ids)).execute(&mut *conn).await.map(|result| result.rows_affected())
}

pub(super) async fn purge_rate_windows(
    conn: &mut sqlx::SqliteConnection,
    tenant_ids: &[Uuid],
) -> Result<u64, sqlx::Error> {
    sqlx::query(r#"DELETE FROM pki_enrollment_rate_windows
           WHERE (scope_kind = 'tenant' AND scope_id IN (SELECT unhex(value) FROM json_each($1)))
              OR (scope_kind = 'entity' AND scope_id IN (
                    SELECT id FROM entities WHERE tenant_id IN (SELECT unhex(value) FROM json_each($1))
                 ))"#).bind(crate::db::native::uuid_array_json(tenant_ids)).execute(&mut *conn).await.map(|result| result.rows_affected())
}

pub(super) async fn purge_object_ids(
    conn: &mut sqlx::SqliteConnection,
    tenant_ids: &[Uuid],
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(r#"SELECT id FROM (SELECT unhex(value) AS id FROM json_each($1)) AS t
           UNION ALL SELECT id FROM entities WHERE tenant_id IN (SELECT unhex(value) FROM json_each($1))
           UNION ALL SELECT c.id FROM credentials c
                     JOIN entities e ON e.id = c.entity_id
                     WHERE e.tenant_id IN (SELECT unhex(value) FROM json_each($1))
           UNION ALL SELECT id FROM object_groups WHERE tenant_id IN (SELECT unhex(value) FROM json_each($1))
           UNION ALL SELECT id FROM principal_groups WHERE tenant_id IN (SELECT unhex(value) FROM json_each($1))
           UNION ALL SELECT id FROM roles WHERE tenant_id IN (SELECT unhex(value) FROM json_each($1))
           UNION ALL SELECT id FROM resources WHERE tenant_id IN (SELECT unhex(value) FROM json_each($1))"#).bind(crate::db::native::uuid_array_json(tenant_ids)).fetch_all(&mut *conn).await
}

pub(super) async fn reactivate_credentials(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(r#"UPDATE credentials AS c SET status = 'active',
               metadata = atom_json_remove(atom_json_remove(c.metadata, 'revoked_at'), 'revocation_reason')
           FROM entities e
           WHERE c.entity_id = e.id
             AND e.tenant_id = $1
             AND e.deleted_at IS NULL
             AND c.status = 'revoked'
             AND c.kind <> 'certificate'
             AND c.metadata->>'revocation_reason' = 'tenant_deleted'"#).bind(id).execute(&mut *conn).await.map(|result| result.rows_affected())
}

pub(super) async fn credential_ids(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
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
    .await
}

pub(super) async fn restore(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    restored_by: Option<Uuid>,
) -> Result<Tenant, sqlx::Error> {
    sqlx::query_as::<_, Tenant>(&format!(
        r#"UPDATE tenants
           SET status = 'active', deleted_at = NULL, deleted_by = NULL,
               updated_by = $2, updated_at = now()
           WHERE id = $1 AND deleted_at IS NOT NULL
           RETURNING {TENANT_COLS}"#,
    ))
    .bind(id)
    .bind(restored_by)
    .fetch_one(&mut *conn)
    .await
}

pub(super) async fn revoke_sessions(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        "UPDATE sessions SET revoked_at = now()
         WHERE revoked_at IS NULL
           AND entity_id IN (SELECT id FROM entities WHERE tenant_id = $1)",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn revoke_credentials(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    actor_id: Option<Uuid>,
) -> Result<Vec<(Uuid, String, Option<Uuid>)>, sqlx::Error> {
    sqlx::query_as::<_, (Uuid, String, Option<Uuid>)>(
        r#"UPDATE credentials AS c SET status = 'revoked',
               metadata = atom_json_merge(c.metadata, json_object(
                   'revoked_at', now(),
                   'revocation_reason', 'tenant_deleted',
                   'revoked_by_entity_id',atom_text($2)))
           FROM entities e
           WHERE c.entity_id = e.id
             AND e.tenant_id = $1
             AND c.status = 'active'
           RETURNING id, kind, issuer_id"#,
    )
    .bind(id)
    .bind(actor_id)
    .fetch_all(&mut *conn)
    .await
}

pub(super) async fn soft_delete(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    deleted_by: Option<Uuid>,
) -> Result<Tenant, sqlx::Error> {
    sqlx::query_as::<_, Tenant>(&format!(
        r#"UPDATE tenants
           SET status = 'deleted', deleted_at = now(), deleted_by = $2,
               updated_by = $2, updated_at = now()
           WHERE id = $1 AND deleted_at IS NULL
           RETURNING {TENANT_COLS}"#,
    ))
    .bind(id)
    .bind(deleted_by)
    .fetch_one(&mut *conn)
    .await
}

pub(super) async fn session_ids(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        r#"SELECT id FROM sessions
           WHERE revoked_at IS NULL
             AND entity_id IN (SELECT id FROM entities WHERE tenant_id = $1)"#,
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
}

pub(super) async fn lock_live(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(r#"SELECT id FROM tenants WHERE id = $1 AND deleted_at IS NULL"#)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn update_tenant(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    req_name: Option<String>,
    alias_is_set: bool,
    alias: Option<String>,
    req_tags: Option<Vec<String>>,
    req_attributes: Option<serde_json::Value>,
    updated_by: Option<Uuid>,
) -> Result<Tenant, sqlx::Error> {
    sqlx::query_as::<_, Tenant>(&format!(
        r#"UPDATE tenants
           SET name       = COALESCE($2, name),
               alias      = CASE WHEN $3 THEN $4 ELSE alias END,
               tags       = COALESCE($5, tags),
               attributes = COALESCE($6, attributes),
               updated_by = $7,
               updated_at = now()
           WHERE id = $1 AND deleted_at IS NULL
           RETURNING {TENANT_COLS}"#,
    ))
    .bind(id)
    .bind(req_name)
    .bind(alias_is_set)
    .bind(alias)
    .bind(req_tags.map(|value| serde_json::to_string(&value).expect("string array serializes")))
    .bind(req_attributes.map(|value| value.to_string()))
    .bind(updated_by)
    .fetch_one(&mut *conn)
    .await
}

pub(super) async fn get_tenant(pool: &sqlx::SqlitePool, id: Uuid) -> Result<Tenant, sqlx::Error> {
    sqlx::query_as::<_, Tenant>(&format!(
        r#"SELECT {TENANT_COLS} FROM tenants WHERE id = $1 AND deleted_at IS NULL"#
    ))
    .bind(id)
    .fetch_one(pool)
    .await
}

pub(super) async fn add_creator_membership(
    conn: &mut sqlx::SqliteConnection,
    plan_tenant_id: Uuid,
    plan_creator_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO tenant_memberships (tenant_id, entity_id, status)
               VALUES ($1, $2, 'active')
               ON CONFLICT (tenant_id, entity_id) DO NOTHING"#,
    )
    .bind(plan_tenant_id)
    .bind(plan_creator_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn creator_kind(
    conn: &mut sqlx::SqliteConnection,
    plan_creator_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar::<_, String>(r#"SELECT kind FROM entities WHERE id = $1"#)
        .bind(plan_creator_id)
        .fetch_optional(&mut *conn)
        .await
}

pub(super) async fn assign_admin(
    conn: &mut sqlx::SqliteConnection,
    plan_tenant_id: Uuid,
    plan_creator_id: Uuid,
    role_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO role_assignments
             (tenant_id, subject_kind, subject_id, role_id)
           VALUES ($1, 'entity', $2, $3)"#,
    )
    .bind(plan_tenant_id)
    .bind(plan_creator_id)
    .bind(role_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn missing_admin_actions(
    conn: &mut sqlx::SqliteConnection,
    capabilities: &[String],
    permission_block_id: Uuid,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar::<_, String>(
        r#"SELECT required.name
           FROM (SELECT value AS name FROM json_each($1)) AS required
           WHERE NOT EXISTS (
               SELECT 1 FROM permission_block_actions pba
               JOIN actions c ON c.id = pba.action_id
               WHERE pba.permission_block_id = $2 AND c.name = required.name
           )
           ORDER BY required.name"#,
    )
    .bind(serde_json::to_string(capabilities).expect("string array serializes"))
    .bind(permission_block_id)
    .fetch_all(&mut *conn)
    .await
}

pub(super) async fn link_admin_block(
    conn: &mut sqlx::SqliteConnection,
    role_id: Uuid,
    permission_block_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO role_permission_blocks (role_id, permission_block_id)
           VALUES ($1, $2)"#,
    )
    .bind(role_id)
    .bind(permission_block_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn link_admin_actions(
    conn: &mut sqlx::SqliteConnection,
    permission_block_id: Uuid,
    capabilities: &[String],
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO permission_block_actions (permission_block_id, action_id)
           SELECT $1, c.id
           FROM actions c
           WHERE c.name IN (SELECT value FROM json_each($2))
           ON CONFLICT DO NOTHING"#,
    )
    .bind(permission_block_id)
    .bind(serde_json::to_string(capabilities).expect("string array serializes"))
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn insert_admin_block(
    conn: &mut sqlx::SqliteConnection,
    plan_tenant_id: Uuid,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        r#"INSERT INTO permission_blocks
              (tenant_id, scope_mode, effect, conditions, managed_by)
           VALUES ($1, 'tenant', 'allow', '{}', 'system:tenant-admin')
           RETURNING id"#,
    )
    .bind(plan_tenant_id)
    .fetch_one(&mut *conn)
    .await
}

pub(super) async fn insert_admin_role(
    conn: &mut sqlx::SqliteConnection,
    role_id: Uuid,
    plan_role_name: &str,
    plan_tenant_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO roles (id, name, tenant_id, description, managed_by)
           VALUES ($1, $2, $3, 'Default tenant administration role', 'system:tenant-admin')"#,
    )
    .bind(role_id)
    .bind(plan_role_name)
    .bind(plan_tenant_id)
    .execute(&mut *conn)
    .await
    .map(|result| result.rows_affected())
}

pub(super) async fn default_actions(
    conn: &mut sqlx::SqliteConnection,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar::<_, String>(
        r#"SELECT a.name
           FROM tenant_admin_default_actions defaults
           JOIN actions a ON a.id = defaults.action_id
           ORDER BY a.name"#,
    )
    .fetch_all(&mut *conn)
    .await
}

pub(super) async fn insert_tenant(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    req_name: String,
    alias: Option<String>,
    req_tags: &[String],
    attrs: serde_json::Value,
    created_by: Option<Uuid>,
) -> Result<Tenant, sqlx::Error> {
    sqlx::query_as::<_, Tenant>(&format!(
        r#"INSERT INTO tenants (id, name, alias, tags, attributes, created_by, updated_by)
           VALUES ($1, $2, $3, $4, $5, $6, $6)
           RETURNING {TENANT_COLS}"#,
    ))
    .bind(id)
    .bind(req_name)
    .bind(alias)
    .bind(serde_json::to_string(req_tags).expect("string array serializes"))
    .bind(attrs.to_string())
    .bind(created_by)
    .fetch_one(&mut *conn)
    .await
}

pub(super) async fn lock_existing(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(r#"SELECT id FROM tenants WHERE id = $1"#)
        .bind(tenant_id)
        .fetch_optional(&mut *conn)
        .await
}

pub(super) async fn lock_active(
    conn: &mut sqlx::SqliteConnection,
    tenant_id: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar::<_, Uuid>(
        r#"SELECT id
           FROM tenants
           WHERE id = $1 AND status = 'active' AND deleted_at IS NULL"#,
    )
    .bind(tenant_id)
    .fetch_optional(&mut *conn)
    .await
}

pub(super) async fn list_tenants(
    pool: &sqlx::SqlitePool,
    params: ListTenants,
) -> Result<TenantList, AppError> {
    let limit = params.limit.clamp(1, 100);
    let offset = params.offset.max(0);
    let id = params.id;
    let id_contains = search_pattern(params.id_contains);
    let name = search_pattern(params.name);
    let alias = search_pattern(params.alias);
    let tags = search_pattern(params.tags);
    let status = params.status;
    let deleted = params.deleted.as_str();
    let q = search_pattern(params.q);
    let order_by = tenant_order_by(params.order, params.dir);

    let items = sqlx::query_as::<_, Tenant>(&format!(
        r#"SELECT {TENANT_COLS} FROM tenants
           WHERE ($2 IS NULL OR name LIKE $2)
             AND ($3 IS NULL OR alias LIKE $3)
             AND ($4 IS NULL OR status = $4)
             AND ($5 IS NULL OR name LIKE $5 OR alias LIKE $5 OR COALESCE((SELECT group_concat(value, ',') FROM json_each(tags)), '') LIKE $5 OR atom_text(attributes) LIKE $5)
             AND ($6 IS NULL OR COALESCE((SELECT group_concat(value, ',') FROM json_each(tags)), '') LIKE $6)
             AND ($9 = 'all'
                  OR ($9 = 'live' AND deleted_at IS NULL)
                  OR ($9 = 'deleted' AND deleted_at IS NOT NULL))
             AND ($1 IS NULL OR id = $1)
             AND ($10 IS NULL OR atom_text(id) LIKE $10)
             ORDER BY {order_by}
           LIMIT $7 OFFSET $8"#,
    ))
    .bind(id)
    .bind(name.clone())
    .bind(alias.clone())
    .bind(status.clone())
    .bind(q.clone())
    .bind(tags.clone())
    .bind(limit)
    .bind(offset)
    .bind(deleted)
    .bind(id_contains.clone())
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    let total: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM tenants
           WHERE ($2 IS NULL OR name LIKE $2)
             AND ($3 IS NULL OR alias LIKE $3)
             AND ($4 IS NULL OR status = $4)
             AND ($5 IS NULL OR name LIKE $5 OR alias LIKE $5 OR COALESCE((SELECT group_concat(value, ',') FROM json_each(tags)), '') LIKE $5 OR atom_text(attributes) LIKE $5)
             AND ($6 IS NULL OR COALESCE((SELECT group_concat(value, ',') FROM json_each(tags)), '') LIKE $6)
             AND ($7 = 'all'
                  OR ($7 = 'live' AND deleted_at IS NULL)
                  OR ($7 = 'deleted' AND deleted_at IS NOT NULL))
             AND ($1 IS NULL OR id = $1)
             AND ($8 IS NULL OR atom_text(id) LIKE $8)"#,
    )
    .bind(id)
    .bind(name)
    .bind(alias)
    .bind(status)
    .bind(q)
    .bind(tags)
    .bind(deleted)
    .bind(id_contains)
    .fetch_one(pool)
    .await
    .map_err(db_err)?;

    Ok(TenantList { items, total })
}

pub(super) async fn list_tenants_for_entity_with_ceiling(
    pool: &sqlx::SqlitePool,
    entity_id: Uuid,
    ceiling_credential_id: Option<Uuid>,
    params: ListTenants,
) -> Result<TenantList, AppError> {
    let limit = params.limit.clamp(1, 100);
    let offset = params.offset.max(0);
    let id = params.id;
    let id_contains = search_pattern(params.id_contains);
    let name = search_pattern(params.name);
    let alias = search_pattern(params.alias);
    let tags = search_pattern(params.tags);
    let status = params.status;
    let deleted = params.deleted.as_str();
    let q = search_pattern(params.q);
    let access_actions = ["read", "manage"];
    let order_by = tenant_order_by_alias(params.order, params.dir);

    // Visibility filter over the one canonical grant expansion
    // (`subject_effective_grants`), consistent with the PDP and the
    // entity/resource/group authorized listers. A tenant is visible when, for
    // SOME requested action (read or manage), the caller holds an unconditional
    // allow whose scope matches the tenant object — at platform, tenant=t,
    // object_kind='tenant', object_type='tenant:tenant', or object=t — that is
    // not overridden by a deny for that same action. Scope matching uses the
    // shared `grant_scope_matches` predicate; recursive group membership and
    // role-linked blocks (carrying their real effect/conditions) are resolved
    // inside the canonical expansion. Deny-override is per-action (a manage deny
    // must not hide a read-visible tenant) and the assignment tenant boundary is
    // honoured.
    // The scoped-token ceiling joins the same shape as the object listings
    // (shared `ceiling_cte`, unconditional entries only — no request context
    // here, matching the coarse gates), applied per action inside the
    // visibility filter so the caller sees `owner visibility ∩ ceiling`.
    let grants_relation = crate::authz::sql::sqlite::subject_effective_grants("$1");
    let ctes: String = format!(
        r#"WITH grants AS (
            SELECT * FROM {grants_relation}
        ),
        access_caps AS (
            SELECT id FROM actions WHERE name IN (SELECT value FROM json_each($6))
        ),
        __CEILING_CTE__"#
    )
    .replace(
        "__CEILING_CTE__",
        &crate::authz::sql::sqlite::ceiling_cte("$10"),
    );
    // A grant covers tenant object `t` when it grants the action `c.id`, its
    // assignment boundary admits `t`, and its scope matches the tenant under the
    // shared predicate. A tenant has no parent/ancestor groups and is its own
    // tenant boundary, so the group-scope arms never match (as before).
    let scope_match = r#"g.capability_id = c.id
              AND (g.tenant_boundary IS NULL OR g.tenant_boundary = t.id)
              AND grant_scope_matches(g.scope_kind, g.scope_ref, 'tenant', 'tenant',
                                      t.id, t.id, '[]', '[]')"#;
    let auth_filter = format!(
        r#"AND EXISTS (
            SELECT 1 FROM access_caps c
            WHERE EXISTS (
                SELECT 1 FROM grants g
                WHERE g.effect = 'allow' AND atom_json_eq(g.conditions, '{{}}')
                  AND {scope_match}
            )
            AND NOT EXISTS (
                SELECT 1 FROM grants g
                WHERE g.effect = 'deny'
                  AND {scope_match}
            )
            AND ($10 IS NULL OR EXISTS (
                SELECT 1 FROM ceiling cl
                WHERE cl.action_id = c.id
                  AND (cl.tenant_id IS NULL OR cl.tenant_id = t.id)
                  AND grant_scope_matches(cl.scope_kind, cl.scope_ref, 'tenant', 'tenant',
                                          t.id, t.id, '[]', '[]')
            ))
        )"#
    );
    // Lifecycle predicate mirrors the PDP, which denies any read on a tenant that
    // is not active (`engine::load_tenant`: inactive/frozen/deleted → deny). A
    // scoped (non-platform) subject must therefore never see a non-active tenant
    // in a listing, regardless of the `status`/`deleted` filter params — that is
    // the platform-admin `list_tenants` path's job, not this one. Keyed on
    // `status` (a soft delete also sets `status = 'deleted'`) plus an explicit
    // tombstone guard so it does not depend on that coupling.
    let base_filter = r#"t.status = 'active'
             AND t.deleted_at IS NULL
             AND ($2 IS NULL OR t.name LIKE $2)
             AND ($3 IS NULL OR t.alias LIKE $3)
             AND ($4 IS NULL OR t.status = $4)
             AND ($5 IS NULL OR t.name LIKE $5 OR t.alias LIKE $5 OR COALESCE((SELECT group_concat(value, ',') FROM json_each(t.tags)), '') LIKE $5 OR atom_text(t.attributes) LIKE $5)
             AND ($11 IS NULL OR COALESCE((SELECT group_concat(value, ',') FROM json_each(t.tags)), '') LIKE $11)
             AND ($9 = 'all'
                  OR ($9 = 'live' AND t.deleted_at IS NULL)
                  OR ($9 = 'deleted' AND t.deleted_at IS NOT NULL))
             AND ($12 IS NULL OR t.id = $12)
             AND ($13 IS NULL OR atom_text(t.id) LIKE $13)"#;

    let items = sqlx::query_as::<_, Tenant>(&format!(
        "{ctes} SELECT {TENANT_COLS} FROM tenants t \
         WHERE {base_filter} {auth_filter} ORDER BY {order_by} LIMIT $7 OFFSET $8"
    ))
    .bind(entity_id)
    .bind(name.clone())
    .bind(alias.clone())
    .bind(status.clone())
    .bind(q.clone())
    .bind(serde_json::to_string(&access_actions).expect("string array serializes"))
    .bind(limit)
    .bind(offset)
    .bind(deleted)
    .bind(ceiling_credential_id)
    .bind(tags.clone())
    .bind(id)
    .bind(id_contains.clone())
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    let total: i64 = sqlx::query_scalar(&format!(
        "{ctes} SELECT COUNT(*) FROM tenants t WHERE {base_filter} {auth_filter}"
    ))
    .bind(entity_id)
    .bind(name)
    .bind(alias)
    .bind(status)
    .bind(q)
    .bind(serde_json::to_string(&access_actions).expect("string array serializes"))
    .bind(0_i64)
    .bind(0_i64)
    .bind(deleted)
    .bind(ceiling_credential_id)
    .bind(tags)
    .bind(id)
    .bind(id_contains)
    .fetch_one(pool)
    .await
    .map_err(db_err)?;

    Ok(TenantList { items, total })
}

pub(super) async fn list_tenant_role_assignments(
    pool: &sqlx::SqlitePool,
    tenant_id: Uuid,
    entity_id: Uuid,
) -> Result<Vec<TenantRoleAssignmentSummary>, AppError> {
    let rows = sqlx::query(
        r#"WITH RECURSIVE subject_groups(group_id, path) AS (
             SELECT gm.group_id, g.name
             FROM group_members gm
             JOIN groups g ON g.id = gm.group_id AND g.status = 'active' AND g.deleted_at IS NULL
             WHERE gm.entity_id = $2
             UNION ALL
             SELECT gh.parent_id, parent.name || ' -> ' || sg.path
             FROM group_hierarchy gh
             JOIN subject_groups sg ON sg.group_id = gh.child_id
             JOIN groups parent ON parent.id = gh.parent_id AND parent.status = 'active' AND parent.deleted_at IS NULL
           ), assignments AS (
             SELECT ra.role_id, 'direct' AS assignment_path
             FROM role_assignments ra
             WHERE ra.subject_kind = 'entity'
               AND ra.subject_id = $2
               AND (ra.tenant_id = $1 OR ra.tenant_id IS NULL)
             UNION ALL
             SELECT ra.role_id, 'group:' || sg.path
             FROM role_assignments ra
             JOIN subject_groups sg ON sg.group_id = ra.subject_id
             WHERE ra.subject_kind = 'group'
               AND (ra.tenant_id = $1 OR ra.tenant_id IS NULL)
           )
           SELECT r.id AS role_id,
                  r.name AS role_name,
                  COALESCE(
                    json_group_array(DISTINCT atom_text(a.name) ORDER BY a.name)
                      FILTER (WHERE a.name IS NOT NULL),
                    '[]'
                  ) AS actions,
                  json_group_array(DISTINCT atom_text(assignments.assignment_path) ORDER BY assignments.assignment_path
                  ) AS assignment_paths
           FROM assignments
           JOIN roles r ON r.id = assignments.role_id AND r.deleted_at IS NULL
           LEFT JOIN role_permission_blocks rpb ON rpb.role_id = r.id
           LEFT JOIN permission_block_actions pba ON pba.permission_block_id = rpb.permission_block_id
           LEFT JOIN actions a ON a.id = pba.action_id
           WHERE r.tenant_id = $1 OR r.tenant_id IS NULL
           GROUP BY r.id, r.name
           ORDER BY r.name, r.id"#,
    )
    .bind(tenant_id)
    .bind(entity_id)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    rows.into_iter()
        .map(|row| {
            Ok(TenantRoleAssignmentSummary {
                role_id: row.try_get("role_id").map_err(db_err)?,
                role_name: row.try_get("role_name").map_err(db_err)?,
                actions: row
                    .try_get::<crate::db::TextList, _>("actions")
                    .map_err(db_err)?
                    .0,
                assignment_paths: row
                    .try_get::<crate::db::TextList, _>("assignment_paths")
                    .map_err(db_err)?
                    .0,
            })
        })
        .collect()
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

fn tenant_order_by_alias(order: TenantOrderField, dir: SortDir) -> &'static str {
    match (order, dir) {
        (TenantOrderField::CreatedAt, SortDir::Asc) => "t.created_at ASC, t.id ASC",
        (TenantOrderField::CreatedAt, SortDir::Desc) => "t.created_at DESC, t.id ASC",
        (TenantOrderField::UpdatedAt, SortDir::Asc) => "t.updated_at ASC NULLS LAST, t.id ASC",
        (TenantOrderField::UpdatedAt, SortDir::Desc) => "t.updated_at DESC NULLS LAST, t.id ASC",
        (TenantOrderField::Name, SortDir::Asc) => "lower(t.name) ASC, t.id ASC",
        (TenantOrderField::Name, SortDir::Desc) => "lower(t.name) DESC, t.id ASC",
        (TenantOrderField::Alias, SortDir::Asc) => "lower(t.alias) ASC NULLS LAST, t.id ASC",
        (TenantOrderField::Alias, SortDir::Desc) => "lower(t.alias) DESC NULLS LAST, t.id ASC",
        (TenantOrderField::Status, SortDir::Asc) => "t.status ASC, t.id ASC",
        (TenantOrderField::Status, SortDir::Desc) => "t.status DESC, t.id ASC",
    }
}

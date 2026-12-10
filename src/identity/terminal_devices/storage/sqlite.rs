use super::*;
use chrono::Utc;

pub(super) async fn binding_device(
    conn: &mut sqlx::SqliteConnection,
    digest: &[u8],
) -> Result<Option<Uuid>, AppError> {
    sqlx::query_scalar(r#"SELECT device_id FROM device_binding_codes WHERE code_digest = $1"#)
        .bind(digest)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn consume_code(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    digest: &[u8],
) -> Result<bool, AppError> {
    let result = sqlx::query(
        r#"DELETE FROM device_binding_codes WHERE device_id = $1 AND code_digest = $2"#,
    )
    .bind(id)
    .bind(digest)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(result.rows_affected() == 1)
}

pub(super) async fn device_tenant(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    sqlx::query_scalar(r#"SELECT tenant_id FROM entities WHERE id = $1 AND kind = 'device' AND deleted_at IS NULL AND tenant_id IS NOT NULL"#)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn lock_device(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    tenant: Uuid,
) -> Result<Option<DeviceRecord>, AppError> {
    sqlx::query_as(r#"SELECT id, tenant_id, status, attributes AS attributes FROM entities WHERE id = $1 AND tenant_id = $2 AND kind = 'device' AND deleted_at IS NULL"#)
        .bind(id)
        .bind(tenant)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn valid_channel(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    tenant: Uuid,
    device: &str,
) -> Result<bool, AppError> {
    sqlx::query_scalar(r#"SELECT EXISTS (SELECT 1 FROM resources WHERE id = $1 AND tenant_id = $2 AND kind = 'channel' AND deleted_at IS NULL AND COALESCE(json_extract(attributes, '$.status'), 'active') = 'active' AND json_extract(attributes, '$.preregistration_device_id') = $3)"#)
        .bind(id)
        .bind(tenant)
        .bind(device)
        .fetch_one(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn owner(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Option<Owner>, AppError> {
    sqlx::query_as(r#"SELECT device_id, owner_user_id, channel_id, device_policy_id, channel_policy_id FROM device_owners WHERE device_id = $1"#)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn create_owner(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    user: Uuid,
    channel: Uuid,
    policies: [Uuid; 2],
) -> Result<(), AppError> {
    sqlx::query(r#"INSERT INTO device_owners (device_id, owner_user_id, channel_id, bound_at, device_policy_id, channel_policy_id) VALUES ($1, $2, $3, $4, $5, $6)"#)
        .bind(id)
        .bind(user)
        .bind(channel)
        .bind(Utc::now())
        .bind(policies[0])
        .bind(policies[1])
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    Ok(())
}

pub(super) async fn remove_owner(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<(), AppError> {
    sqlx::query(r#"DELETE FROM device_owners WHERE device_id = $1"#)
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    Ok(())
}

pub(super) async fn create_code(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    digest: &[u8],
) -> Result<(), AppError> {
    sqlx::query(r#"INSERT INTO device_binding_codes (device_id, code_digest) VALUES ($1, $2)"#)
        .bind(id)
        .bind(digest)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    Ok(())
}

pub(super) async fn recipient(
    conn: &mut sqlx::SqliteConnection,
    email: &str,
) -> Result<Option<Uuid>, AppError> {
    sqlx::query_scalar(r#"SELECT u.id FROM entity_emails em JOIN entities u ON u.id = em.entity_id JOIN principal_group_members g ON g.entity_id = u.id WHERE em.email = $1 AND em.verified_at IS NOT NULL AND em.deleted_at IS NULL AND u.status = 'active' AND u.kind = 'human' AND u.deleted_at IS NULL AND g.group_id = $2"#)
        .bind(email)
        .bind(TERMINAL_GROUP)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn share(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Option<Share>, AppError> {
    sqlx::query_as(r#"SELECT id, device_id, shared_by, recipient_user_id, status FROM device_shares WHERE id = $1"#)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn create_share(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    device: Uuid,
    owner: Uuid,
    recipient: Uuid,
) -> Result<bool, AppError> {
    let result = sqlx::query(r#"INSERT INTO device_shares (id, device_id, shared_by, recipient_user_id, access_level, status, created_at)
         VALUES ($1, $2, $3, $4, 'read_only', 'pending', $5)
         ON CONFLICT (device_id, recipient_user_id) WHERE status <> 'revoked' DO NOTHING"#)
        .bind(id)
        .bind(device)
        .bind(owner)
        .bind(recipient)
        .bind(Utc::now())
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    Ok(result.rows_affected() == 1)
}

pub(super) async fn change_share(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
    status: &str,
) -> Result<(), AppError> {
    sqlx::query(r#"UPDATE device_shares SET status = $2 WHERE id = $1"#)
        .bind(id)
        .bind(status)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    Ok(())
}

pub(super) async fn attach_policy(
    conn: &mut sqlx::SqliteConnection,
    share: Uuid,
    policy: Uuid,
) -> Result<(), AppError> {
    sqlx::query(r#"INSERT INTO device_share_policies (share_id, atom_policy_id) VALUES ($1, $2)"#)
        .bind(share)
        .bind(policy)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    Ok(())
}

pub(super) async fn share_policies(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Vec<Uuid>, AppError> {
    sqlx::query_scalar(r#"SELECT atom_policy_id FROM device_share_policies WHERE share_id = $1 ORDER BY atom_policy_id"#)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn live_device_shares(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Vec<Share>, AppError> {
    sqlx::query_as(r#"SELECT id, device_id, shared_by, recipient_user_id, status FROM device_shares WHERE device_id = $1 AND status <> 'revoked' ORDER BY id"#)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn owners_for_entity(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Vec<Owner>, AppError> {
    sqlx::query_as(r#"SELECT device_id, owner_user_id, channel_id, device_policy_id, channel_policy_id FROM device_owners WHERE device_id = $1 OR owner_user_id = $1 ORDER BY device_id"#)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn incoming_for_entity(
    conn: &mut sqlx::SqliteConnection,
    id: Uuid,
) -> Result<Vec<Share>, AppError> {
    sqlx::query_as(r#"SELECT id, device_id, shared_by, recipient_user_id, status FROM device_shares WHERE recipient_user_id = $1 AND status <> 'revoked' ORDER BY id"#)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn ensure_tenant_membership(
    conn: &mut sqlx::SqliteConnection,
    tenant: Uuid,
    user: Uuid,
) -> Result<(), AppError> {
    sqlx::query(r#"INSERT INTO tenant_memberships (tenant_id, entity_id, status) VALUES ($1, $2, 'active') ON CONFLICT (tenant_id, entity_id) DO NOTHING"#)
        .bind(tenant)
        .bind(user)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    Ok(())
}

pub(super) async fn action(
    conn: &mut sqlx::SqliteConnection,
    name: &str,
) -> Result<Uuid, AppError> {
    sqlx::query_scalar(r#"SELECT id FROM actions WHERE name = $1"#)
        .bind(name)
        .fetch_one(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn devices(
    conn: &mut sqlx::SqliteConnection,
    user: Uuid,
) -> Result<Vec<DeviceView>, AppError> {
    sqlx::query_as(r#"SELECT d.id, d.name, d.external_id, d.status, d.tenant_id AS workspace_id, o.channel_id,
           CASE WHEN o.owner_user_id = $1 THEN 'owner' ELSE 'shared' END AS access,
           CASE WHEN o.owner_user_id = $1 THEN NULL ELSE owner.name END AS shared_by
         FROM device_owners o
         JOIN entities d ON d.id = o.device_id
         JOIN entities owner ON owner.id = o.owner_user_id
         JOIN tenants t ON t.id = d.tenant_id
         WHERE d.deleted_at IS NULL AND owner.deleted_at IS NULL AND owner.status = 'active'
           AND t.deleted_at IS NULL AND t.status = 'active'
           AND (o.owner_user_id = $1 OR EXISTS (
               SELECT 1 FROM device_shares s WHERE s.device_id = d.id AND s.shared_by = o.owner_user_id
                 AND s.recipient_user_id = $1 AND s.status = 'active'))
         ORDER BY d.name, d.id"#)
        .bind(user)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)
}

pub(super) async fn shares(
    conn: &mut sqlx::SqliteConnection,
    user: Uuid,
) -> Result<Vec<ShareView>, AppError> {
    sqlx::query_as(
        r#"SELECT s.id, s.device_id, d.name AS device_name, owner.name AS shared_by,
           CASE WHEN s.shared_by = $1 THEN recipient.name ELSE NULL END AS recipient,
           s.access_level, s.status,
           CASE WHEN s.shared_by = $1 THEN 'outgoing' ELSE 'incoming' END AS direction
         FROM device_shares s
         JOIN device_owners o ON o.device_id = s.device_id AND o.owner_user_id = s.shared_by
         JOIN entities d ON d.id = s.device_id
         JOIN entities owner ON owner.id = s.shared_by
         JOIN entities recipient ON recipient.id = s.recipient_user_id
         JOIN tenants t ON t.id = d.tenant_id
         WHERE (s.shared_by = $1 OR s.recipient_user_id = $1) AND s.status <> 'revoked'
           AND d.deleted_at IS NULL AND owner.deleted_at IS NULL AND owner.status = 'active'
           AND recipient.deleted_at IS NULL AND recipient.status = 'active'
           AND t.deleted_at IS NULL AND t.status = 'active'
         ORDER BY s.created_at DESC, s.id"#,
    )
    .bind(user)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)
}

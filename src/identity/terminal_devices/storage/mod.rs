use super::*;

mod postgres;
mod sqlite;

pub(super) async fn binding_device(
    tx: &mut DbTransaction<'_>,
    digest: &[u8],
) -> Result<Option<Uuid>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::binding_device(conn, digest).await,
        DbTransaction::Sqlite(conn) => sqlite::binding_device(conn, digest).await,
    }
}

pub(super) async fn consume_code(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    digest: &[u8],
) -> Result<bool, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::consume_code(conn, id, digest).await,
        DbTransaction::Sqlite(conn) => sqlite::consume_code(conn, id, digest).await,
    }
}

pub(super) async fn device_tenant(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::device_tenant(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::device_tenant(conn, id).await,
    }
}

pub(super) async fn lock_device(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    tenant: Uuid,
) -> Result<Option<DeviceRecord>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::lock_device(conn, id, tenant).await,
        DbTransaction::Sqlite(conn) => sqlite::lock_device(conn, id, tenant).await,
    }
}

pub(super) async fn valid_channel(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    tenant: Uuid,
    device: &str,
) -> Result<bool, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::valid_channel(conn, id, tenant, device).await,
        DbTransaction::Sqlite(conn) => sqlite::valid_channel(conn, id, tenant, device).await,
    }
}

pub(super) async fn owner(tx: &mut DbTransaction<'_>, id: Uuid) -> Result<Option<Owner>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::owner(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::owner(conn, id).await,
    }
}

pub(super) async fn create_owner(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    user: Uuid,
    channel: Uuid,
    policies: [Uuid; 2],
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::create_owner(conn, id, user, channel, policies).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::create_owner(conn, id, user, channel, policies).await
        }
    }
}

pub(super) async fn remove_owner(tx: &mut DbTransaction<'_>, id: Uuid) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::remove_owner(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::remove_owner(conn, id).await,
    }
}

pub(super) async fn create_code(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    digest: &[u8],
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::create_code(conn, id, digest).await,
        DbTransaction::Sqlite(conn) => sqlite::create_code(conn, id, digest).await,
    }
}

pub(super) async fn recipient(
    tx: &mut DbTransaction<'_>,
    email: &str,
) -> Result<Option<Uuid>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::recipient(conn, email).await,
        DbTransaction::Sqlite(conn) => sqlite::recipient(conn, email).await,
    }
}

pub(super) async fn share(tx: &mut DbTransaction<'_>, id: Uuid) -> Result<Option<Share>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::share(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::share(conn, id).await,
    }
}

pub(super) async fn create_share(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    device: Uuid,
    owner: Uuid,
    recipient: Uuid,
) -> Result<bool, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::create_share(conn, id, device, owner, recipient).await
        }
        DbTransaction::Sqlite(conn) => {
            sqlite::create_share(conn, id, device, owner, recipient).await
        }
    }
}

pub(super) async fn change_share(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    status: &str,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::change_share(conn, id, status).await,
        DbTransaction::Sqlite(conn) => sqlite::change_share(conn, id, status).await,
    }
}

pub(super) async fn attach_policy(
    tx: &mut DbTransaction<'_>,
    share: Uuid,
    policy: Uuid,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::attach_policy(conn, share, policy).await,
        DbTransaction::Sqlite(conn) => sqlite::attach_policy(conn, share, policy).await,
    }
}

pub(super) async fn share_policies(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Vec<Uuid>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::share_policies(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::share_policies(conn, id).await,
    }
}

pub(super) async fn live_device_shares(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Vec<Share>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::live_device_shares(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::live_device_shares(conn, id).await,
    }
}

pub(super) async fn owners_for_entity(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Vec<Owner>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::owners_for_entity(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::owners_for_entity(conn, id).await,
    }
}

pub(super) async fn incoming_for_entity(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Vec<Share>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::incoming_for_entity(conn, id).await,
        DbTransaction::Sqlite(conn) => sqlite::incoming_for_entity(conn, id).await,
    }
}

pub(super) async fn ensure_tenant_membership(
    tx: &mut DbTransaction<'_>,
    tenant: Uuid,
    user: Uuid,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(conn) => {
            postgres::ensure_tenant_membership(conn, tenant, user).await
        }
        DbTransaction::Sqlite(conn) => sqlite::ensure_tenant_membership(conn, tenant, user).await,
    }
}

pub(super) async fn action(tx: &mut DbTransaction<'_>, name: &str) -> Result<Uuid, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::action(conn, name).await,
        DbTransaction::Sqlite(conn) => sqlite::action(conn, name).await,
    }
}

pub(super) async fn devices(
    tx: &mut DbTransaction<'_>,
    user: Uuid,
) -> Result<Vec<DeviceView>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::devices(conn, user).await,
        DbTransaction::Sqlite(conn) => sqlite::devices(conn, user).await,
    }
}

pub(super) async fn shares(
    tx: &mut DbTransaction<'_>,
    user: Uuid,
) -> Result<Vec<ShareView>, AppError> {
    match tx {
        DbTransaction::Postgres(conn) => postgres::shares(conn, user).await,
        DbTransaction::Sqlite(conn) => sqlite::shares(conn, user).await,
    }
}

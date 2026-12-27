//! DB-gated tests for the gRPC credential authentication path.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m23_authenticate_credential -- --ignored
//! ```

use crate::common;

use atom::db::Database;
use atom::{
    auth::encode_jwt,
    config::Config,
    error::AppError,
    grpc::{
        self,
        proto::{auth_service_client::AuthServiceClient, AuthenticateCredentialRequest},
    },
    identity::{repo as identity_repo, service as identity_service},
    keys::{self, ActiveKeys},
    models::{
        entity::CreateEntity, enums::EntityKind, tenant::CreateTenant, token::CreateSharedKey,
    },
    state::AppState,
    tenants::repo as tenant_repo,
};
use serde_json::json;
use tokio::time::{sleep, Duration};
use tonic::{metadata::MetadataValue, transport::Channel, Code, Request};
use uuid::Uuid;

const DEVICE_SECRET: &str = "dev1_key";

fn slug(prefix: &str) -> String {
    let id = Uuid::new_v4().simple().to_string();
    format!("{prefix}-{}", &id[..12])
}

async fn active_keys(pool: &Database) -> ActiveKeys {
    keys::rotate(pool, &Config::for_tests().signing_keys)
        .await
        .expect("rotate signing key")
}

async fn token_for(pool: &Database, keys: &ActiveKeys, entity_id: Uuid) -> String {
    let cfg = Config::for_tests();
    let session = identity_repo::create_session(pool, entity_id, 3600)
        .await
        .expect("create session");
    encode_jwt(
        entity_id,
        session.id,
        None,
        &keys.primary,
        3600,
        &cfg.jwt_issuer,
        &cfg.jwt_audience,
    )
    .expect("encode jwt")
}

async fn make_tenant(pool: &Database) -> (Uuid, String) {
    let alias = slug("dom");
    let tenant = tenant_repo::create_tenant(
        pool,
        CreateTenant {
            id: None,
            name: slug("tenant"),
            alias: Some(alias.clone()),
            tags: vec![],
            attributes: json!({}),
        },
        None,
    )
    .await
    .expect("create tenant");
    (tenant.id, alias)
}

async fn make_device(pool: &Database, tenant_id: Uuid) -> (Uuid, String, String, Uuid) {
    let name = slug("dev");
    let alias = slug("meter");
    let device = identity_repo::create_entity(
        pool,
        CreateEntity {
            id: None,
            kind: Some(EntityKind::Device),
            name: name.clone(),
            alias: Some(alias.clone()),
            external_id: None,
            tenant_id: Some(tenant_id),
            attributes: json!({}),
        },
    )
    .await
    .expect("create device");
    identity_service::create_password(pool, device.id, DEVICE_SECRET)
        .await
        .expect("create password");
    let credential_id: Uuid = crate::common::db::query_scalar(
        "SELECT id FROM credentials WHERE entity_id = $1 AND kind = 'password' LIMIT 1",
    )
    .bind(device.id)
    .fetch_one(pool)
    .await
    .expect("password credential");
    (device.id, name, alias, credential_id)
}

async fn make_service(pool: &Database) -> Uuid {
    identity_repo::create_entity(
        pool,
        CreateEntity {
            id: None,
            kind: Some(EntityKind::Service),
            name: slug("svc"),
            alias: None,
            external_id: None,
            tenant_id: None,
            attributes: json!({}),
        },
    )
    .await
    .expect("create service")
    .id
}

#[tokio::test]
#[ignore]
async fn credential_authenticates_uuid_name_and_alias_without_session() {
    let pool = common::pool().await;
    let cfg = Config::for_tests();
    let (tenant_id, _) = make_tenant(&pool).await;
    let (entity_id, name, alias, credential_id) = make_device(&pool, tenant_id).await;

    for identifier in [entity_id.to_string(), name, alias] {
        let authenticated = identity_service::authenticate_password_credential_in_tenant(
            &pool,
            &cfg,
            &identifier,
            DEVICE_SECRET,
            Some(tenant_id),
        )
        .await
        .expect("authenticate credential");
        assert_eq!(authenticated.entity_id, entity_id);
        assert_eq!(authenticated.tenant_id, Some(tenant_id));
        assert_eq!(authenticated.credential_id, credential_id);
    }

    let sessions: i64 =
        crate::common::db::query_scalar("SELECT COUNT(*) FROM sessions WHERE entity_id = $1")
            .bind(entity_id)
            .fetch_one(&pool)
            .await
            .expect("session count");
    assert_eq!(sessions, 0, "credential auth must not create sessions");
}

/// Every sign-in attempt so far, as if made that much earlier.
async fn attempts_earlier(pool: &Database, identifier: &str, secs: i64) {
    crate::common::db::query(
        "UPDATE auth_login_attempts
         SET created_at = created_at - ($2::bigint * interval '1 second')
         WHERE identifier = $1",
    )
    .on_sqlite(
        "UPDATE auth_login_attempts SET created_at = atom_ts_add(created_at, -($2))
         WHERE identifier = $1",
    )
    .bind(identifier.to_string())
    .bind(secs)
    .execute(pool)
    .await
    .expect("move attempts back");
}

/// A device that keeps trying with the right key gets in once its wrong ones are
/// too old to count: what is refused while locked out does not lock it anew.
#[tokio::test]
#[ignore]
async fn retries_while_locked_out_do_not_extend_the_lockout() {
    let pool = common::pool().await;
    let cfg = Config::for_tests();
    let (tenant_id, _) = make_tenant(&pool).await;
    let (entity_id, name, _, _) = make_device(&pool, tenant_id).await;
    let sign_in = |secret: &'static str| {
        identity_service::authenticate_password_credential_in_tenant(
            &pool,
            &cfg,
            &name,
            secret,
            Some(tenant_id),
        )
    };
    let (limit, window) = (cfg.login_failure_limit, cfg.login_failure_window_secs);

    for _ in 0..limit {
        let wrong = sign_in("wrong").await.expect_err("a wrong key");
        assert!(matches!(wrong, AppError::Unauthorized(_)), "{wrong:?}");
    }
    attempts_earlier(&pool, &name, window / 2).await;
    for secret in [DEVICE_SECRET, "wrong"].repeat(limit as usize) {
        let locked = sign_in(secret).await.expect_err("locked out");
        assert!(matches!(locked, AppError::RateLimited { .. }), "{locked:?}");
    }

    attempts_earlier(&pool, &name, window / 2 + 60).await;
    let authenticated = sign_in(DEVICE_SECRET).await.expect("the lockout is over");
    assert_eq!(authenticated.entity_id, entity_id);

    // Wrong keys count again from here.
    for _ in 0..limit {
        let wrong = sign_in("wrong").await.expect_err("a wrong key");
        assert!(matches!(wrong, AppError::Unauthorized(_)), "{wrong:?}");
    }
    let locked = sign_in(DEVICE_SECRET).await.expect_err("locked out anew");
    assert!(matches!(locked, AppError::RateLimited { .. }), "{locked:?}");
}

/// Attempts too old to lock anyone out are deleted, however many batches they
/// take, and those that still count stay.
#[tokio::test]
#[ignore]
async fn old_sign_in_attempts_are_deleted() {
    let pool = common::pool().await;
    let mut cfg = Config::for_tests();
    cfg.purge.batch_size = 2;
    let keys = active_keys(&pool).await;
    let state = AppState::new(pool.clone(), cfg.clone(), keys, None);
    let (tenant_id, _) = make_tenant(&pool).await;
    let (_, old, _, _) = make_device(&pool, tenant_id).await;
    let (_, locked, _, _) = make_device(&pool, tenant_id).await;
    let sign_in = |name: String, secret: &'static str| {
        let (pool, cfg) = (&pool, &cfg);
        async move {
            identity_service::authenticate_password_credential_in_tenant(
                pool,
                cfg,
                &name,
                secret,
                Some(tenant_id),
            )
            .await
        }
    };
    let kept = |name: String| {
        let pool = &pool;
        async move {
            crate::common::db::query_scalar::<i64>(
                "SELECT COUNT(*) FROM auth_login_attempts WHERE identifier = $1",
            )
            .bind(name)
            .fetch_one(pool)
            .await
            .expect("attempts")
        }
    };
    let (limit, window) = (cfg.login_failure_limit, cfg.login_failure_window_secs);
    for _ in 0..limit {
        sign_in(old.clone(), DEVICE_SECRET)
            .await
            .expect("signed in");
        sign_in(locked.clone(), "wrong")
            .await
            .expect_err("a wrong key");
    }
    attempts_earlier(&pool, &old, window + 60).await;
    attempts_earlier(&pool, &locked, window - 60).await;

    let stop = tokio_util::sync::CancellationToken::new();
    let worker = atom::purge::spawn_login_attempt_cleanup_with_shutdown(state, stop.clone());
    for _ in 0..100 {
        if kept(old.clone()).await == 0 {
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    stop.cancel();
    worker.await.expect("the worker ends when told to");
    assert_eq!(kept(old).await, 0);
    assert_eq!(kept(locked.clone()).await, limit);
    let refused = sign_in(locked, DEVICE_SECRET)
        .await
        .expect_err("locked out");
    assert!(
        matches!(refused, AppError::RateLimited { .. }),
        "{refused:?}"
    );
}

#[tokio::test]
#[ignore]
async fn credential_authentication_rejects_wrong_secret_revoked_credential_and_bad_selector() {
    let pool = common::pool().await;
    let cfg = Config::for_tests();
    let (tenant_id, tenant_alias) = make_tenant(&pool).await;
    let (entity_id, name, _, _) = make_device(&pool, tenant_id).await;

    let wrong = identity_service::authenticate_password_credential_in_tenant(
        &pool,
        &cfg,
        &name,
        "wrong-secret",
        Some(tenant_id),
    )
    .await
    .expect_err("wrong secret must be rejected");
    assert!(wrong.to_string().contains("invalid credentials"));

    crate::common::db::query("UPDATE credentials SET status = 'revoked' WHERE entity_id = $1")
        .bind(entity_id)
        .execute(&pool)
        .await
        .expect("revoke credential");
    let revoked = identity_service::authenticate_password_credential_in_tenant(
        &pool,
        &cfg,
        &name,
        DEVICE_SECRET,
        Some(tenant_id),
    )
    .await
    .expect_err("revoked credential must be rejected");
    assert!(revoked.to_string().contains("invalid credentials"));

    let bad_selector = identity_service::resolve_credential_auth_tenant(
        &pool,
        Some(tenant_id),
        Some(&tenant_alias),
    )
    .await
    .expect_err("tenant id and alias cannot both be set");
    assert!(bad_selector
        .to_string()
        .contains("provide either tenant_id or tenant_alias"));
}

#[tokio::test]
#[ignore]
async fn credential_authentication_rejects_inactive_or_deleted_principals() {
    let pool = common::pool().await;
    let cfg = Config::for_tests();

    let (inactive_tenant_id, _) = make_tenant(&pool).await;
    let (_, inactive_name, _, _) = make_device(&pool, inactive_tenant_id).await;
    crate::common::db::query(
        "UPDATE entities SET status = 'inactive' WHERE name = $1 AND tenant_id = $2",
    )
    .bind(&inactive_name)
    .bind(inactive_tenant_id)
    .execute(&pool)
    .await
    .expect("deactivate entity");
    let inactive = identity_service::authenticate_password_credential_in_tenant(
        &pool,
        &cfg,
        &inactive_name,
        DEVICE_SECRET,
        Some(inactive_tenant_id),
    )
    .await
    .expect_err("inactive entity must be rejected");
    assert!(inactive.to_string().contains("entity is not active"));

    let (deleted_entity_tenant_id, _) = make_tenant(&pool).await;
    let (_, deleted_entity_name, _, _) = make_device(&pool, deleted_entity_tenant_id).await;
    crate::common::db::query(
        "UPDATE entities SET deleted_at = now() WHERE name = $1 AND tenant_id = $2",
    )
    .bind(&deleted_entity_name)
    .bind(deleted_entity_tenant_id)
    .execute(&pool)
    .await
    .expect("soft delete entity");
    let deleted_entity = identity_service::authenticate_password_credential_in_tenant(
        &pool,
        &cfg,
        &deleted_entity_name,
        DEVICE_SECRET,
        Some(deleted_entity_tenant_id),
    )
    .await
    .expect_err("deleted entity must be rejected");
    assert!(deleted_entity.to_string().contains("invalid credentials"));

    let (inactive_scope_id, _) = make_tenant(&pool).await;
    crate::common::db::query("UPDATE tenants SET status = 'inactive' WHERE id = $1")
        .bind(inactive_scope_id)
        .execute(&pool)
        .await
        .expect("deactivate tenant");
    let inactive_tenant =
        identity_service::resolve_credential_auth_tenant(&pool, Some(inactive_scope_id), None)
            .await
            .expect_err("inactive tenant must be rejected");
    assert!(inactive_tenant.to_string().contains("tenant is not active"));

    let (deleted_scope_id, _) = make_tenant(&pool).await;
    crate::common::db::query(
        "UPDATE tenants SET status = 'deleted', deleted_at = now() WHERE id = $1",
    )
    .bind(deleted_scope_id)
    .execute(&pool)
    .await
    .expect("soft delete tenant");
    let deleted_tenant =
        identity_service::resolve_credential_auth_tenant(&pool, Some(deleted_scope_id), None)
            .await
            .expect_err("deleted tenant must be rejected");
    assert!(deleted_tenant.to_string().contains("invalid credentials"));
}

#[tokio::test]
#[ignore]
async fn grpc_authenticate_credential_requires_service_auth_and_returns_identity() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let state = AppState::new(pool.clone(), Config::for_tests(), keys.clone(), None);
    let listener = grpc::bind_listener("127.0.0.1:0".parse().expect("addr"))
        .await
        .expect("bind grpc");
    let addr = listener.local_addr().expect("local addr");
    let grpc_state = state.clone();
    tokio::spawn(async move {
        let _ = grpc::serve(listener, grpc_state, None).await;
    });

    let (tenant_id, tenant_alias) = make_tenant(&pool).await;
    let (entity_id, _, alias, credential_id) = make_device(&pool, tenant_id).await;
    let shared_secret = format!("manual-grpc-key-{}", Uuid::new_v4());
    let shared_key = identity_service::create_shared_key(
        &pool,
        &Config::for_tests().signing_keys,
        entity_id,
        CreateSharedKey {
            expires_at: None,
            description: Some("gRPC imported key".into()),
            key: Some(shared_secret.clone()),
        },
    )
    .await
    .expect("create shared key");
    let admin_token = token_for(&pool, &keys, common::admin_id()).await;
    let service_id = make_service(&pool).await;
    let service_token = token_for(&pool, &keys, service_id).await;

    let mut client = auth_client(addr).await;
    let missing = client
        .authenticate_credential(AuthenticateCredentialRequest {
            identifier: alias.clone(),
            secret: DEVICE_SECRET.into(),
            kind: "password".into(),
            tenant_id: String::new(),
            tenant_alias: tenant_alias.clone(),
        })
        .await
        .expect_err("missing caller metadata");
    assert_eq!(missing.code(), Code::Unauthenticated);

    let denied = client
        .authenticate_credential(authed_request(
            &service_token,
            AuthenticateCredentialRequest {
                identifier: alias.clone(),
                secret: DEVICE_SECRET.into(),
                kind: "password".into(),
                tenant_id: String::new(),
                tenant_alias: tenant_alias.clone(),
            },
        ))
        .await
        .expect_err("caller without authz.check must be denied");
    assert_eq!(denied.code(), Code::PermissionDenied);

    let response = client
        .authenticate_credential(authed_request(
            &admin_token,
            AuthenticateCredentialRequest {
                identifier: alias,
                secret: DEVICE_SECRET.into(),
                kind: String::new(),
                tenant_id: String::new(),
                tenant_alias,
            },
        ))
        .await
        .expect("authenticate credential")
        .into_inner();
    assert_eq!(response.entity_id, entity_id.to_string());
    assert_eq!(response.tenant_id, tenant_id.to_string());
    assert_eq!(response.credential_id, credential_id.to_string());

    let shared_response = client
        .authenticate_credential(authed_request(
            &admin_token,
            AuthenticateCredentialRequest {
                identifier: entity_id.to_string(),
                secret: shared_secret.clone(),
                kind: "shared_key".into(),
                tenant_id: tenant_id.to_string(),
                tenant_alias: String::new(),
            },
        ))
        .await
        .expect("authenticate shared key")
        .into_inner();
    assert_eq!(shared_response.entity_id, entity_id.to_string());
    assert_eq!(
        shared_response.credential_id,
        shared_key.credential_id.to_string()
    );

    let wrong_kind = client
        .authenticate_credential(authed_request(
            &admin_token,
            AuthenticateCredentialRequest {
                identifier: entity_id.to_string(),
                secret: shared_secret,
                kind: "password".into(),
                tenant_id: tenant_id.to_string(),
                tenant_alias: String::new(),
            },
        ))
        .await
        .expect_err("shared key must not authenticate as password");
    assert_eq!(wrong_kind.code(), Code::Unauthenticated);

    let unsupported = client
        .authenticate_credential(authed_request(
            &admin_token,
            AuthenticateCredentialRequest {
                identifier: entity_id.to_string(),
                secret: DEVICE_SECRET.into(),
                kind: "api_key".into(),
                tenant_id: tenant_id.to_string(),
                tenant_alias: String::new(),
            },
        ))
        .await
        .expect_err("unsupported kind");
    assert_eq!(unsupported.code(), Code::InvalidArgument);
}

fn authed_request<T>(token: &str, message: T) -> Request<T> {
    let mut request = Request::new(message);
    let value = format!("Bearer {token}")
        .parse::<MetadataValue<_>>()
        .expect("metadata value");
    request.metadata_mut().insert("authorization", value);
    request
}

async fn auth_client(addr: std::net::SocketAddr) -> AuthServiceClient<Channel> {
    let endpoint = format!("http://{addr}");
    for _ in 0..20 {
        if let Ok(channel) = Channel::from_shared(endpoint.clone())
            .expect("grpc endpoint")
            .connect()
            .await
        {
            return AuthServiceClient::new(channel);
        }
        sleep(Duration::from_millis(25)).await;
    }
    let channel = Channel::from_shared(endpoint)
        .expect("grpc endpoint")
        .connect()
        .await
        .expect("connect grpc client");
    AuthServiceClient::new(channel)
}

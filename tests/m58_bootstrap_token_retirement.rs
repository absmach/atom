//! Config-managed access token retirement (`#122`) and `ScopeMode::Owner`
//! bootstrap validation.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m58_bootstrap_token_retirement -- --ignored
//! ATOM_TEST_BACKEND=sqlite cargo test --test m58_bootstrap_token_retirement -- --ignored
//! ```

mod common;

use atom::{
    bootstrap::{
        apply, apply_with_cache_and_events, BootstrapConfig, BootstrapCredential, BootstrapEntity,
        ScopeMode,
    },
    config::Config,
    db::Database,
    identity::access_tokens,
    models::{
        enums::{EntityKind, EntityStatus},
        tenant::CreateTenant,
        token::CreateAccessToken,
    },
    tenants::repo as tenant_repo,
};
use common::pool;
use serde_json::{json, Value};
use uuid::Uuid;

fn make_bootstrap_token(cred_id: Uuid, secret_char: &str) -> String {
    format!("atom_{}_{}", cred_id.simple(), secret_char.repeat(64))
}

fn service_entity_cfg(entity_id: Uuid, credentials: Vec<BootstrapCredential>) -> BootstrapConfig {
    BootstrapConfig {
        entities: vec![BootstrapEntity {
            id: entity_id,
            kind: EntityKind::Service,
            name: format!("m58-svc-{entity_id}"),
            alias: None,
            status: EntityStatus::Active,
            attributes: None,
            tenant_id: None,
            credentials,
        }],
        ..Default::default()
    }
}

fn tenant_service_entity_cfg(
    tenant_id: Uuid,
    entity_id: Uuid,
    credentials: Vec<BootstrapCredential>,
) -> BootstrapConfig {
    BootstrapConfig {
        entities: vec![BootstrapEntity {
            id: entity_id,
            kind: EntityKind::Service,
            name: format!("m58-svc-{entity_id}"),
            alias: None,
            status: EntityStatus::Active,
            attributes: None,
            tenant_id: Some(tenant_id),
            credentials,
        }],
        ..Default::default()
    }
}

async fn credential_status_and_metadata(pool: &Database, cred_id: Uuid) -> Option<(String, Value)> {
    crate::common::db::query_as(
        "SELECT status, metadata FROM credentials WHERE id = $1",
        r#"SELECT status, metadata FROM credentials WHERE id = $1"#,
    )
    .bind(cred_id)
    .fetch_optional(pool)
    .await
    .expect("query credential status and metadata")
}

async fn outbox_revoke_count(pool: &Database, cred_id: Uuid) -> i64 {
    crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM event_outbox WHERE event = 'credential.revoke' AND payload->>'target_id' = $1",
        r#"SELECT COUNT(*) FROM event_outbox WHERE event = 'credential.revoke' AND payload->>'target_id' = $1"#,
    )
    .bind(cred_id.to_string())
    .fetch_one(pool)
    .await
    .expect("count outbox credential.revoke")
}

async fn outbox_revoke_details(pool: &Database, cred_id: Uuid) -> Value {
    crate::common::db::query_scalar(
        "SELECT payload->'details' FROM event_outbox WHERE event = 'credential.revoke' AND payload->>'target_id' = $1 ORDER BY created_at DESC LIMIT 1",
        r#"SELECT payload->'details' FROM event_outbox WHERE event = 'credential.revoke' AND payload->>'target_id' = $1 ORDER BY created_at DESC LIMIT 1"#,
    )
    .bind(cred_id.to_string())
    .fetch_one(pool)
    .await
    .expect("fetch outbox credential.revoke details")
}

async fn audit_revoke_count(pool: &Database, cred_id: Uuid) -> i64 {
    crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM audit_logs WHERE event = 'credential.revoke' AND target_kind = 'credential' AND target_id = $1",
        r#"SELECT COUNT(*) FROM audit_logs WHERE event = 'credential.revoke' AND target_kind = 'credential' AND target_id = $1"#,
    )
    .bind(cred_id)
    .fetch_one(pool)
    .await
    .expect("count audit credential.revoke")
}

async fn audit_revoke_details(pool: &Database, cred_id: Uuid) -> Value {
    crate::common::db::query_scalar(
        "SELECT details FROM audit_logs WHERE event = 'credential.revoke' AND target_kind = 'credential' AND target_id = $1 ORDER BY created_at DESC LIMIT 1",
        r#"SELECT details FROM audit_logs WHERE event = 'credential.revoke' AND target_kind = 'credential' AND target_id = $1 ORDER BY created_at DESC LIMIT 1"#,
    )
    .bind(cred_id)
    .fetch_one(pool)
    .await
    .expect("fetch audit credential.revoke details")
}

#[test]
fn scope_mode_owner_bootstrap_validation() {
    let valid_yaml = r#"
permission_blocks:
  - id: 44444444-4444-4444-4444-444444444401
    scope:
      mode: owner
    actions: [read]
  - id: 44444444-4444-4444-4444-444444444402
    scope:
      mode: owner
      tenant_id: 33333333-3333-3333-3333-333333333333
    actions: [read]
  - id: 44444444-4444-4444-4444-444444444403
    scope:
      mode: owner
      tenant_id: 33333333-3333-3333-3333-333333333333
      object_kind: resource
    actions: [read]
  - id: 44444444-4444-4444-4444-444444444404
    scope:
      mode: owner
      tenant_id: 33333333-3333-3333-3333-333333333333
      object_kind: resource
      object_type: resource:posts
    actions: [read, write, delete]
"#;
    let cfg: BootstrapConfig = serde_yaml::from_str(valid_yaml).expect("parse valid owner yaml");
    cfg.validate().expect("validate valid owner scopes");
    assert!(cfg
        .permission_blocks
        .iter()
        .all(|block| block.scope.mode == ScopeMode::Owner));

    for invalid_yaml in [
        r#"
permission_blocks:
  - id: 44444444-4444-4444-4444-444444444405
    scope:
      mode: owner
      object_kind: entity
    actions: [read]
"#,
        r#"
permission_blocks:
  - id: 44444444-4444-4444-4444-444444444406
    scope:
      mode: owner
      object_type: resource:posts
    actions: [read]
"#,
        r#"
permission_blocks:
  - id: 44444444-4444-4444-4444-444444444407
    scope:
      mode: owner
      object_kind: resource
      object_type: entity:device
    actions: [read]
"#,
        r#"
permission_blocks:
  - id: 44444444-4444-4444-4444-444444444408
    scope:
      mode: owner
      object_kind: resource
      object_type: "resource:"
    actions: [read]
"#,
        r#"
permission_blocks:
  - id: 44444444-4444-4444-4444-444444444409
    scope:
      mode: owner
      object_id: 99999999-9999-9999-9999-999999999999
    actions: [read]
"#,
        r#"
permission_blocks:
  - id: 44444444-4444-4444-4444-444444444410
    scope:
      mode: owner
      group_id: aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa
    actions: [read]
"#,
    ] {
        let cfg: BootstrapConfig = serde_yaml::from_str(invalid_yaml).expect("parse invalid yaml");
        assert!(
            cfg.validate().is_err(),
            "invalid owner scope must fail validation: {invalid_yaml}"
        );
    }
}

#[tokio::test]
#[ignore]
async fn bootstrap_retired_true_revokes_active_config_token_and_is_idempotent() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let entity_id = Uuid::new_v4();
    let cred_id = Uuid::new_v4();
    let token = make_bootstrap_token(cred_id, "a");

    let active_cfg = service_entity_cfg(
        entity_id,
        vec![BootstrapCredential::AccessToken {
            token: token.clone(),
            name: "service-token".to_string(),
            description: Some("active".to_string()),
            retired: false,
        }],
    );
    apply(&p, &signing_keys, &active_cfg)
        .await
        .expect("provision active bootstrap token");

    let (status, _) = credential_status_and_metadata(&p, cred_id)
        .await
        .expect("active credential row");
    assert_eq!(status, "active");

    let retired_cfg = service_entity_cfg(
        entity_id,
        vec![BootstrapCredential::AccessToken {
            token: token.clone(),
            name: "service-token".to_string(),
            description: Some("active".to_string()),
            retired: true,
        }],
    );
    apply_with_cache_and_events(&p, &signing_keys, &retired_cfg, None, true)
        .await
        .expect("retire bootstrap token");

    let (status, metadata) = credential_status_and_metadata(&p, cred_id)
        .await
        .expect("revoked credential row");
    assert_eq!(status, "revoked");
    assert_eq!(metadata["revocation_reason"], "config_retired");
    assert!(metadata["revoked_at"].as_str().is_some());

    assert_eq!(outbox_revoke_count(&p, cred_id).await, 1);
    let outbox_details = outbox_revoke_details(&p, cred_id).await;
    assert_eq!(outbox_details["revocation_reason"], "config_retired");
    assert_eq!(outbox_details["credential_id"], cred_id.to_string());

    assert_eq!(audit_revoke_count(&p, cred_id).await, 1);
    let audit_details = audit_revoke_details(&p, cred_id).await;
    assert_eq!(audit_details["revocation_reason"], "config_retired");
    assert_eq!(audit_details["credential_id"], cred_id.to_string());

    // Re-running with retired: true must be an idempotent no-op without
    // duplicating outbox or audit events.
    apply_with_cache_and_events(&p, &signing_keys, &retired_cfg, None, true)
        .await
        .expect("idempotent re-run of retired token");
    assert_eq!(outbox_revoke_count(&p, cred_id).await, 1);
    assert_eq!(audit_revoke_count(&p, cred_id).await, 1);

    // Flipping retired back to false must fail closed.
    let err = apply(&p, &signing_keys, &active_cfg)
        .await
        .expect_err("cannot un-retire a revoked config token");
    assert!(
        err.to_string().contains("different owner, kind, status"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
#[ignore]
async fn bootstrap_retired_missing_token_is_noop() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let entity_id = Uuid::new_v4();
    let missing_cred_id = Uuid::new_v4();
    let token = make_bootstrap_token(missing_cred_id, "b");

    let cfg = service_entity_cfg(
        entity_id,
        vec![BootstrapCredential::AccessToken {
            token,
            name: "never-created".to_string(),
            description: None,
            retired: true,
        }],
    );
    apply_with_cache_and_events(&p, &signing_keys, &cfg, None, true)
        .await
        .expect("retiring absent token must be a no-op");

    assert!(credential_status_and_metadata(&p, missing_cred_id)
        .await
        .is_none());
    assert_eq!(outbox_revoke_count(&p, missing_cred_id).await, 0);
    assert_eq!(audit_revoke_count(&p, missing_cred_id).await, 0);
}

#[tokio::test]
#[ignore]
async fn bootstrap_retired_api_managed_or_wrong_owner_token_fails_closed() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let entity_a = Uuid::new_v4();
    let entity_b = Uuid::new_v4();
    let other_cred_id = Uuid::new_v4();
    let other_token = make_bootstrap_token(other_cred_id, "c");

    let seed_cfg = BootstrapConfig {
        entities: vec![
            BootstrapEntity {
                id: entity_a,
                kind: EntityKind::Service,
                name: format!("m58-svc-{entity_a}"),
                alias: None,
                status: EntityStatus::Active,
                attributes: None,
                tenant_id: None,
                credentials: vec![],
            },
            BootstrapEntity {
                id: entity_b,
                kind: EntityKind::Service,
                name: format!("m58-svc-{entity_b}"),
                alias: None,
                status: EntityStatus::Active,
                attributes: None,
                tenant_id: None,
                credentials: vec![BootstrapCredential::AccessToken {
                    token: other_token.clone(),
                    name: "b-token".to_string(),
                    description: None,
                    retired: false,
                }],
            },
        ],
        ..Default::default()
    };
    apply(&p, &signing_keys, &seed_cfg)
        .await
        .expect("seed entities");

    let api_token = access_tokens::create_access_token(
        &p,
        &signing_keys,
        entity_a,
        CreateAccessToken {
            name: "api-managed".to_string(),
            description: None,
            expires_at: None,
            permissions: vec![],
        },
        false,
    )
    .await
    .expect("create api-managed token");

    let retire_api_cfg = service_entity_cfg(
        entity_a,
        vec![BootstrapCredential::AccessToken {
            token: api_token.token,
            name: "api-managed".to_string(),
            description: None,
            retired: true,
        }],
    );
    let err = apply_with_cache_and_events(&p, &signing_keys, &retire_api_cfg, None, true)
        .await
        .expect_err("API-managed token retirement via bootstrap must fail closed");
    assert!(
        err.to_string().contains("config-managed access token"),
        "unexpected error: {err}"
    );
    let (api_status, _) = credential_status_and_metadata(&p, api_token.credential_id)
        .await
        .expect("api token still exists");
    assert_eq!(api_status, "active");
    assert_eq!(outbox_revoke_count(&p, api_token.credential_id).await, 0);

    // Attempting to retire entity B's token under entity A must also fail closed.
    let wrong_owner_cfg = service_entity_cfg(
        entity_a,
        vec![BootstrapCredential::AccessToken {
            token: other_token,
            name: "b-token".to_string(),
            description: None,
            retired: true,
        }],
    );
    let err = apply_with_cache_and_events(&p, &signing_keys, &wrong_owner_cfg, None, true)
        .await
        .expect_err("wrong-owner token retirement via bootstrap must fail closed");
    assert!(
        err.to_string().contains("config-managed access token"),
        "unexpected error: {err}"
    );
    let (other_status, _) = credential_status_and_metadata(&p, other_cred_id)
        .await
        .expect("other entity token still exists");
    assert_eq!(other_status, "active");
    assert_eq!(outbox_revoke_count(&p, other_cred_id).await, 0);
}

#[tokio::test]
#[ignore]
async fn bootstrap_omission_retires_removed_config_token_while_preserving_undeclared_entities_and_api_tokens(
) {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let entity_a = Uuid::new_v4();
    let entity_b = Uuid::new_v4();
    let tok_a1_id = Uuid::new_v4();
    let tok_a2_id = Uuid::new_v4();
    let tok_b1_id = Uuid::new_v4();
    let tok_a1 = make_bootstrap_token(tok_a1_id, "1");
    let tok_a2 = make_bootstrap_token(tok_a2_id, "2");
    let tok_b1 = make_bootstrap_token(tok_b1_id, "3");

    let initial_cfg = BootstrapConfig {
        entities: vec![
            BootstrapEntity {
                id: entity_a,
                kind: EntityKind::Service,
                name: format!("m58-omission-a-{entity_a}"),
                alias: None,
                status: EntityStatus::Active,
                attributes: None,
                tenant_id: None,
                credentials: vec![
                    BootstrapCredential::AccessToken {
                        token: tok_a1.clone(),
                        name: "a-keep".to_string(),
                        description: None,
                        retired: false,
                    },
                    BootstrapCredential::AccessToken {
                        token: tok_a2,
                        name: "a-omit".to_string(),
                        description: None,
                        retired: false,
                    },
                ],
            },
            BootstrapEntity {
                id: entity_b,
                kind: EntityKind::Service,
                name: format!("m58-omission-b-{entity_b}"),
                alias: None,
                status: EntityStatus::Active,
                attributes: None,
                tenant_id: None,
                credentials: vec![BootstrapCredential::AccessToken {
                    token: tok_b1,
                    name: "b-keep".to_string(),
                    description: None,
                    retired: false,
                }],
            },
        ],
        ..Default::default()
    };
    apply(&p, &signing_keys, &initial_cfg)
        .await
        .expect("seed initial config tokens");

    let api_tok = access_tokens::create_access_token(
        &p,
        &signing_keys,
        entity_a,
        CreateAccessToken {
            name: "a-api-managed".to_string(),
            description: None,
            expires_at: None,
            permissions: vec![],
        },
        false,
    )
    .await
    .expect("create api token on entity_a");

    // Partial/updated config declaring only entity_a with only tok_a1:
    // - tok_a2 (config-managed, omitted from entity_a) must be retired
    // - api_tok (API-managed on entity_a) must remain active
    // - tok_b1 (config-managed on undeclared entity_b) must remain active
    let updated_cfg = BootstrapConfig {
        entities: vec![BootstrapEntity {
            id: entity_a,
            kind: EntityKind::Service,
            name: format!("m58-omission-a-{entity_a}"),
            alias: None,
            status: EntityStatus::Active,
            attributes: None,
            tenant_id: None,
            credentials: vec![BootstrapCredential::AccessToken {
                token: tok_a1,
                name: "a-keep".to_string(),
                description: None,
                retired: false,
            }],
        }],
        ..Default::default()
    };
    apply_with_cache_and_events(&p, &signing_keys, &updated_cfg, None, true)
        .await
        .expect("re-apply with omitted token");

    let (status_a1, _) = credential_status_and_metadata(&p, tok_a1_id)
        .await
        .expect("tok_a1 exists");
    assert_eq!(status_a1, "active");

    let (status_a2, metadata_a2) = credential_status_and_metadata(&p, tok_a2_id)
        .await
        .expect("tok_a2 exists");
    assert_eq!(status_a2, "revoked");
    assert_eq!(metadata_a2["revocation_reason"], "config_retired");
    assert!(metadata_a2["revoked_at"].as_str().is_some());
    assert_eq!(outbox_revoke_count(&p, tok_a2_id).await, 1);
    assert_eq!(
        outbox_revoke_details(&p, tok_a2_id).await["revocation_reason"],
        "config_retired"
    );
    assert_eq!(audit_revoke_count(&p, tok_a2_id).await, 1);
    assert_eq!(
        audit_revoke_details(&p, tok_a2_id).await["revocation_reason"],
        "config_retired"
    );

    let (status_api, _) = credential_status_and_metadata(&p, api_tok.credential_id)
        .await
        .expect("api_tok exists");
    assert_eq!(status_api, "active");

    let (status_b1, _) = credential_status_and_metadata(&p, tok_b1_id)
        .await
        .expect("tok_b1 exists");
    assert_eq!(status_b1, "active");
}

#[tokio::test]
#[ignore]
async fn bootstrap_retired_true_overwrites_tenant_deleted_and_prevents_tenant_restore_resurrection()
{
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let tenant = tenant_repo::create_tenant(
        &p,
        CreateTenant {
            id: None,
            name: format!("m58-tenant-explicit-{}", Uuid::new_v4()),
            alias: None,
            tags: vec![],
            attributes: json!({}),
        },
        None,
    )
    .await
    .expect("create api-managed tenant");
    let entity_id = Uuid::new_v4();
    let cred_id = Uuid::new_v4();
    let token = make_bootstrap_token(cred_id, "d");

    let active_cfg = tenant_service_entity_cfg(
        tenant.id,
        entity_id,
        vec![BootstrapCredential::AccessToken {
            token: token.clone(),
            name: "service-token".to_string(),
            description: Some("active".to_string()),
            retired: false,
        }],
    );
    apply(&p, &signing_keys, &active_cfg)
        .await
        .expect("provision config token inside api-managed tenant");

    tenant_repo::soft_delete_tenant_with_audit(
        &p,
        false,
        Some(common::admin_id()),
        tenant.id,
        Some(common::admin_id()),
    )
    .await
    .expect("soft-delete api-managed tenant");
    let (status, metadata) = credential_status_and_metadata(&p, cred_id)
        .await
        .expect("credential after tenant soft delete");
    assert_eq!(status, "revoked");
    assert_eq!(metadata["revocation_reason"], "tenant_deleted");
    assert_eq!(
        metadata["revoked_by_entity_id"],
        common::admin_id().to_string()
    );

    let retired_cfg = tenant_service_entity_cfg(
        tenant.id,
        entity_id,
        vec![BootstrapCredential::AccessToken {
            token,
            name: "service-token".to_string(),
            description: Some("active".to_string()),
            retired: true,
        }],
    );
    apply_with_cache_and_events(&p, &signing_keys, &retired_cfg, None, true)
        .await
        .expect("explicit retirement overwrites tenant_deleted provenance");

    let (status, metadata) = credential_status_and_metadata(&p, cred_id)
        .await
        .expect("credential after explicit retirement");
    assert_eq!(status, "revoked");
    assert_eq!(metadata["revocation_reason"], "config_retired");
    assert!(
        metadata.get("revoked_by_entity_id").is_none(),
        "stale tenant_deleted actor must be stripped: {metadata}"
    );
    let retired_revoked_at = metadata["revoked_at"]
        .as_str()
        .expect("revoked_at stamped")
        .to_string();
    assert_eq!(outbox_revoke_count(&p, cred_id).await, 1);
    let outbox_details = outbox_revoke_details(&p, cred_id).await;
    assert_eq!(outbox_details["revocation_reason"], "config_retired");
    assert_eq!(outbox_details["retirement_mode"], "explicit");
    assert_eq!(audit_revoke_count(&p, cred_id).await, 1);
    assert_eq!(
        audit_revoke_details(&p, cred_id).await["revocation_reason"],
        "config_retired"
    );

    tenant_repo::restore_tenant(&p, tenant.id, Some(common::admin_id()))
        .await
        .expect("restore api-managed tenant");
    let (status, metadata) = credential_status_and_metadata(&p, cred_id)
        .await
        .expect("credential after tenant restore");
    assert_eq!(
        status, "revoked",
        "tenant restore must not resurrect a config_retired token"
    );
    assert_eq!(metadata["revocation_reason"], "config_retired");
    assert!(metadata.get("revoked_by_entity_id").is_none());

    // Idempotent re-run must not emit duplicate events or overwrite revoked_at.
    apply_with_cache_and_events(&p, &signing_keys, &retired_cfg, None, true)
        .await
        .expect("idempotent re-run of explicit retirement");
    assert_eq!(outbox_revoke_count(&p, cred_id).await, 1);
    assert_eq!(audit_revoke_count(&p, cred_id).await, 1);
    let (_, rerun_metadata) = credential_status_and_metadata(&p, cred_id)
        .await
        .expect("credential after idempotent re-run");
    assert_eq!(rerun_metadata["revoked_at"], retired_revoked_at);
}

#[tokio::test]
#[ignore]
async fn bootstrap_omission_overwrites_tenant_deleted_and_prevents_tenant_restore_resurrection() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let tenant = tenant_repo::create_tenant(
        &p,
        CreateTenant {
            id: None,
            name: format!("m58-tenant-omitted-{}", Uuid::new_v4()),
            alias: None,
            tags: vec![],
            attributes: json!({}),
        },
        None,
    )
    .await
    .expect("create api-managed tenant");
    let entity_id = Uuid::new_v4();
    let cred_id = Uuid::new_v4();
    let token = make_bootstrap_token(cred_id, "e");

    let active_cfg = tenant_service_entity_cfg(
        tenant.id,
        entity_id,
        vec![BootstrapCredential::AccessToken {
            token,
            name: "omitted-token".to_string(),
            description: None,
            retired: false,
        }],
    );
    apply(&p, &signing_keys, &active_cfg)
        .await
        .expect("provision config token inside api-managed tenant");

    tenant_repo::soft_delete_tenant_with_audit(
        &p,
        false,
        Some(common::admin_id()),
        tenant.id,
        Some(common::admin_id()),
    )
    .await
    .expect("soft-delete api-managed tenant");
    let (status, metadata) = credential_status_and_metadata(&p, cred_id)
        .await
        .expect("credential after tenant soft delete");
    assert_eq!(status, "revoked");
    assert_eq!(metadata["revocation_reason"], "tenant_deleted");
    assert_eq!(
        metadata["revoked_by_entity_id"],
        common::admin_id().to_string()
    );

    let omitted_cfg = tenant_service_entity_cfg(tenant.id, entity_id, vec![]);
    apply_with_cache_and_events(&p, &signing_keys, &omitted_cfg, None, true)
        .await
        .expect("omission retirement overwrites tenant_deleted provenance");

    let (status, metadata) = credential_status_and_metadata(&p, cred_id)
        .await
        .expect("credential after omission retirement");
    assert_eq!(status, "revoked");
    assert_eq!(metadata["revocation_reason"], "config_retired");
    assert!(
        metadata.get("revoked_by_entity_id").is_none(),
        "stale tenant_deleted actor must be stripped: {metadata}"
    );
    let retired_revoked_at = metadata["revoked_at"]
        .as_str()
        .expect("revoked_at stamped")
        .to_string();
    assert_eq!(outbox_revoke_count(&p, cred_id).await, 1);
    let outbox_details = outbox_revoke_details(&p, cred_id).await;
    assert_eq!(outbox_details["revocation_reason"], "config_retired");
    assert_eq!(outbox_details["retirement_mode"], "omitted");
    assert_eq!(audit_revoke_count(&p, cred_id).await, 1);
    assert_eq!(
        audit_revoke_details(&p, cred_id).await["revocation_reason"],
        "config_retired"
    );

    tenant_repo::restore_tenant(&p, tenant.id, Some(common::admin_id()))
        .await
        .expect("restore api-managed tenant");
    let (status, metadata) = credential_status_and_metadata(&p, cred_id)
        .await
        .expect("credential after tenant restore");
    assert_eq!(
        status, "revoked",
        "tenant restore must not resurrect an omitted config_retired token"
    );
    assert_eq!(metadata["revocation_reason"], "config_retired");
    assert!(metadata.get("revoked_by_entity_id").is_none());

    // Idempotent re-run must not emit duplicate events or overwrite revoked_at.
    apply_with_cache_and_events(&p, &signing_keys, &omitted_cfg, None, true)
        .await
        .expect("idempotent re-run of omission retirement");
    assert_eq!(outbox_revoke_count(&p, cred_id).await, 1);
    assert_eq!(audit_revoke_count(&p, cred_id).await, 1);
    let (_, rerun_metadata) = credential_status_and_metadata(&p, cred_id)
        .await
        .expect("credential after idempotent re-run");
    assert_eq!(rerun_metadata["revoked_at"], retired_revoked_at);
}

#[tokio::test]
#[ignore]
async fn bootstrap_retired_true_overwrites_missing_or_non_config_revocation_reason_idempotently() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let entity_id = Uuid::new_v4();
    let missing_reason_cred_id = Uuid::new_v4();
    let manual_reason_cred_id = Uuid::new_v4();
    let missing_reason_tok = make_bootstrap_token(missing_reason_cred_id, "f");
    let manual_reason_tok = make_bootstrap_token(manual_reason_cred_id, "9");

    let active_cfg = service_entity_cfg(
        entity_id,
        vec![
            BootstrapCredential::AccessToken {
                token: missing_reason_tok.clone(),
                name: "missing-reason".to_string(),
                description: None,
                retired: false,
            },
            BootstrapCredential::AccessToken {
                token: manual_reason_tok.clone(),
                name: "manual-reason".to_string(),
                description: None,
                retired: false,
            },
        ],
    );
    apply(&p, &signing_keys, &active_cfg)
        .await
        .expect("seed config tokens");

    crate::common::db::query(
        "UPDATE credentials SET status = 'revoked', metadata = $2 WHERE id = $1",
        r#"UPDATE credentials SET status = 'revoked', metadata = $2 WHERE id = $1"#,
    )
    .bind(missing_reason_cred_id)
    .bind(json!({ "name": "missing-reason", "description": null }))
    .execute(&p)
    .await
    .expect("set missing revocation_reason");

    crate::common::db::query(
        "UPDATE credentials SET status = 'revoked', metadata = $2 WHERE id = $1",
        r#"UPDATE credentials SET status = 'revoked', metadata = $2 WHERE id = $1"#,
    )
    .bind(manual_reason_cred_id)
    .bind(json!({
        "name": "manual-reason",
        "description": null,
        "revocation_reason": "manual",
        "revoked_by_entity_id": common::admin_id().to_string(),
    }))
    .execute(&p)
    .await
    .expect("set non-config revocation_reason");

    let retired_cfg = service_entity_cfg(
        entity_id,
        vec![
            BootstrapCredential::AccessToken {
                token: missing_reason_tok,
                name: "missing-reason".to_string(),
                description: None,
                retired: true,
            },
            BootstrapCredential::AccessToken {
                token: manual_reason_tok,
                name: "manual-reason".to_string(),
                description: None,
                retired: true,
            },
        ],
    );
    apply_with_cache_and_events(&p, &signing_keys, &retired_cfg, None, true)
        .await
        .expect("retired: true stamps config_retired on non-config revoked tokens");

    let mut revoked_ats = Vec::new();
    for cred_id in [missing_reason_cred_id, manual_reason_cred_id] {
        let (status, metadata) = credential_status_and_metadata(&p, cred_id)
            .await
            .expect("retired credential exists");
        assert_eq!(status, "revoked");
        assert_eq!(metadata["revocation_reason"], "config_retired");
        assert!(metadata.get("revoked_by_entity_id").is_none());
        let revoked_at = metadata["revoked_at"]
            .as_str()
            .expect("revoked_at stamped")
            .to_string();
        revoked_ats.push((cred_id, revoked_at));
        assert_eq!(outbox_revoke_count(&p, cred_id).await, 1);
        assert_eq!(audit_revoke_count(&p, cred_id).await, 1);
    }

    // Re-run must be an idempotent no-op for both tokens.
    apply_with_cache_and_events(&p, &signing_keys, &retired_cfg, None, true)
        .await
        .expect("idempotent re-run");
    for (cred_id, prev_revoked_at) in revoked_ats {
        assert_eq!(outbox_revoke_count(&p, cred_id).await, 1);
        assert_eq!(audit_revoke_count(&p, cred_id).await, 1);
        let (_, metadata) = credential_status_and_metadata(&p, cred_id)
            .await
            .expect("credential still exists");
        assert_eq!(metadata["revoked_at"], prev_revoked_at);
    }
}

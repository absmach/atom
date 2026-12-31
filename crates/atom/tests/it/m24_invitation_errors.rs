//! DB-gated tests for tenant invitation state-specific errors.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m24_invitation_errors -- --ignored
//! ```

use crate::common::{self, app::World, db::query_as};

use atom::db::Database;
use atom::{
    error::AppError,
    models::{
        enums::InvitationState,
        tenant::{CreateTenantInvitation, ListTenantInvitations},
    },
    tenants::repo as tenant_repo,
};
use axum::http::Method;
use serde_json::{json, Value};
use sqlx::types::Json;
use uuid::Uuid;

async fn make_entity(pool: &Database, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
    )
    .bind(id)
    .bind(name)
    .execute(pool)
    .await
    .expect("insert entity");
    id
}

async fn make_tenant(pool: &Database, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO tenants (id, name) VALUES ($1, $2)")
        .bind(id)
        .bind(name)
        .execute(pool)
        .await
        .expect("insert tenant");
    id
}

async fn add_email(pool: &Database, entity_id: Uuid, email: &str) {
    crate::common::db::query(
        "INSERT INTO entity_emails (id, entity_id, email, verified_at) VALUES ($1, $2, $3, now())",
    )
    .bind(Uuid::new_v4())
    .bind(entity_id)
    .bind(email)
    .execute(pool)
    .await
    .expect("insert entity email");
}

async fn add_unverified_email(pool: &Database, entity_id: Uuid, email: &str) {
    crate::common::db::query(
        "INSERT INTO entity_emails (id, entity_id, email) VALUES ($1, $2, $3)",
    )
    .bind(Uuid::new_v4())
    .bind(entity_id)
    .bind(email)
    .execute(pool)
    .await
    .expect("insert unverified entity email");
}

async fn insert_user_invitation(
    pool: &Database,
    tenant_id: Uuid,
    inviter_id: Uuid,
    invitee_id: Uuid,
) -> Uuid {
    crate::common::db::query_scalar(
        r#"INSERT INTO tenant_invitations
             (id, tenant_id, invitee_user_id, invited_by, expires_at)
           VALUES ($1, $2, $3, $4, now() + interval '1 hour')
           RETURNING id"#,
    )
    .on_sqlite(
        r#"INSERT INTO tenant_invitations
             (id, tenant_id, invitee_user_id, invited_by, expires_at)
           VALUES ($1, $2, $3, $4, atom_ts_add(now(), (3600)))
           RETURNING id"#,
    )
    .bind(Uuid::new_v4())
    .bind(tenant_id)
    .bind(invitee_id)
    .bind(inviter_id)
    .fetch_one(pool)
    .await
    .expect("insert invitation")
}

async fn create_email_invitation(
    pool: &Database,
    tenant_id: Uuid,
    inviter_id: Uuid,
    email: &str,
) -> (Uuid, String) {
    common::make_tenant_admin(pool, inviter_id, tenant_id).await;
    let created = tenant_repo::create_invitation(
        pool,
        false,
        tenant_id,
        &common::signed_in(inviter_id),
        CreateTenantInvitation {
            invitee_user_id: None,
            invitee_email: Some(email.to_string()),
            roles: vec![],
        },
        3600,
    )
    .await
    .expect("create invitation");
    (
        created.invitation.id,
        created.token.expect("email invitation token"),
    )
}

async fn set_invitation_state(pool: &Database, invitation_id: Uuid, state: &str) {
    let query = match state {
        "accepted" => "UPDATE tenant_invitations SET accepted_at = now() WHERE id = $1",
        "rejected" => "UPDATE tenant_invitations SET rejected_at = now() WHERE id = $1",
        "revoked" => "UPDATE tenant_invitations SET revoked_at = now() WHERE id = $1",
        "expired" => {
            "UPDATE tenant_invitations SET expires_at = now() - interval '1 hour' WHERE id = $1"
        }
        _ => panic!("unknown invitation state {state}"),
    };
    let sqlite_query = match state {
        "accepted" => "UPDATE tenant_invitations SET accepted_at = now() WHERE id = $1",
        "rejected" => "UPDATE tenant_invitations SET rejected_at = now() WHERE id = $1",
        "revoked" => "UPDATE tenant_invitations SET revoked_at = now() WHERE id = $1",
        "expired" => {
            "UPDATE tenant_invitations SET expires_at = atom_ts_add(now(), -3600) WHERE id = $1"
        }
        _ => panic!("unknown invitation state {state}"),
    };
    crate::common::db::query(query)
        .on_sqlite(sqlite_query)
        .bind(invitation_id)
        .execute(pool)
        .await
        .expect("set invitation state");
}

fn assert_err_contains<T>(result: Result<T, AppError>, expected: &str) {
    match result {
        Ok(_) => panic!("expected error containing {expected}"),
        Err(err) => {
            let message = err.to_string();
            assert!(
                message.contains(expected),
                "expected error containing {expected}, got {message}"
            );
        }
    }
}

fn unknown_invitation_token() -> String {
    format!("atomi_{}_{}", Uuid::new_v4().simple(), "ab".repeat(32))
}

fn replace_token_secret(token: &str) -> String {
    let (prefix, _) = token.rsplit_once('_').expect("token has secret");
    format!("{prefix}_{}", "cd".repeat(32))
}

#[tokio::test]
#[ignore]
async fn direct_invitation_accept_reports_state_specific_errors() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("inviter-{}", Uuid::new_v4())).await;
    let invitee = make_entity(&pool, &format!("invitee-{}", Uuid::new_v4())).await;

    for (state, expected) in [
        ("accepted", "invitation already accepted"),
        ("rejected", "invitation already rejected"),
        ("revoked", "invitation already revoked"),
        ("expired", "invitation expired"),
    ] {
        let tenant = make_tenant(&pool, &format!("invitation-{state}-{}", Uuid::new_v4())).await;
        let invitation = insert_user_invitation(&pool, tenant, inviter, invitee).await;
        set_invitation_state(&pool, invitation, state).await;

        assert_err_contains(
            tenant_repo::accept_invitation(&pool, false, tenant, invitee).await,
            expected,
        );
    }

    let tenant = make_tenant(&pool, &format!("invitation-missing-{}", Uuid::new_v4())).await;
    assert_err_contains(
        tenant_repo::accept_invitation(&pool, false, tenant, invitee).await,
        "tenant invitation not found",
    );
}

#[tokio::test]
#[ignore]
async fn invitation_token_accept_reports_state_specific_errors() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("token-inviter-{}", Uuid::new_v4())).await;
    let invitee = make_entity(&pool, &format!("token-invitee-{}", Uuid::new_v4())).await;
    let email = format!("invitee-{}@example.test", Uuid::new_v4());
    add_email(&pool, invitee, &email).await;

    for (state, expected) in [
        ("accepted", "invitation already accepted"),
        ("rejected", "invitation already rejected"),
        ("revoked", "invitation already revoked"),
        ("expired", "invitation expired"),
    ] {
        let tenant = make_tenant(&pool, &format!("token-{state}-{}", Uuid::new_v4())).await;
        let (invitation, token) = create_email_invitation(&pool, tenant, inviter, &email).await;
        set_invitation_state(&pool, invitation, state).await;

        assert_err_contains(
            tenant_repo::accept_invitation_token(&pool, false, &token, invitee).await,
            expected,
        );
    }

    assert_err_contains(
        tenant_repo::accept_invitation_token(&pool, false, &unknown_invitation_token(), invitee)
            .await,
        "invitation not found",
    );

    let invalid_tenant = make_tenant(&pool, &format!("token-invalid-{}", Uuid::new_v4())).await;
    let (_, valid_token) = create_email_invitation(&pool, invalid_tenant, inviter, &email).await;
    assert_err_contains(
        tenant_repo::accept_invitation_token(
            &pool,
            false,
            &replace_token_secret(&valid_token),
            invitee,
        )
        .await,
        "invalid invitation token",
    );

    let wrong_user_tenant =
        make_tenant(&pool, &format!("token-wrong-user-{}", Uuid::new_v4())).await;
    let (_, token) = create_email_invitation(&pool, wrong_user_tenant, inviter, &email).await;
    let other = make_entity(&pool, &format!("token-other-{}", Uuid::new_v4())).await;
    assert_err_contains(
        tenant_repo::accept_invitation_token(&pool, false, &token, other).await,
        "invitation does not belong to this user",
    );
}

#[tokio::test]
#[ignore]
async fn email_invitation_token_proves_and_records_address_ownership() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("verified-inviter-{}", Uuid::new_v4())).await;
    let claimant = make_entity(&pool, &format!("verified-claimant-{}", Uuid::new_v4())).await;
    let email = format!("verified-{}@example.test", Uuid::new_v4());
    add_unverified_email(&pool, claimant, &email).await;
    let tenant = make_tenant(&pool, &format!("verified-tenant-{}", Uuid::new_v4())).await;
    let (invitation_id, token) = create_email_invitation(&pool, tenant, inviter, &email).await;

    let bound_invitee: Option<Uuid> = crate::common::db::query_scalar(
        "SELECT invitee_user_id FROM tenant_invitations WHERE id = $1",
    )
    .bind(invitation_id)
    .fetch_one(&pool)
    .await
    .expect("invitation binding");
    assert_eq!(
        bound_invitee, None,
        "an unverified address must not bind an invitation to an entity"
    );

    let hidden = tenant_repo::list_user_invitations(
        &pool,
        claimant,
        ListTenantInvitations {
            limit: 100,
            offset: 0,
            state: Some(InvitationState::Pending),
        },
    )
    .await
    .expect("list invitations for unverified address");
    assert_eq!(hidden.total, 0);
    assert!(hidden.items.is_empty());

    assert_err_contains(
        tenant_repo::accept_invitation(&pool, false, tenant, claimant).await,
        "tenant invitation not found",
    );
    assert_err_contains(
        tenant_repo::accept_invitation_token(&pool, false, &replace_token_secret(&token), claimant)
            .await,
        "invalid invitation token",
    );
    let still_unverified: Option<chrono::DateTime<chrono::Utc>> = crate::common::db::query_scalar(
        "SELECT verified_at FROM entity_emails WHERE entity_id = $1",
    )
    .bind(claimant)
    .fetch_one(&pool)
    .await
    .expect("verification state after invalid token");
    assert!(still_unverified.is_none());

    let accepted_tenant = tenant_repo::accept_invitation_token(&pool, false, &token, claimant)
        .await
        .expect("mailbox token proves the claimant owns the address");
    assert_eq!(accepted_tenant, tenant);

    let verified_at: Option<chrono::DateTime<chrono::Utc>> = crate::common::db::query_scalar(
        "SELECT verified_at FROM entity_emails WHERE entity_id = $1",
    )
    .bind(claimant)
    .fetch_one(&pool)
    .await
    .expect("verification timestamp after token acceptance");
    assert!(verified_at.is_some());

    let accepted_by: Option<Uuid> = crate::common::db::query_scalar(
        "SELECT accepted_by FROM tenant_invitations WHERE id = $1 AND invitee_user_id = $2",
    )
    .bind(invitation_id)
    .bind(claimant)
    .fetch_one(&pool)
    .await
    .expect("accepted invitation binding");
    assert_eq!(accepted_by, Some(claimant));

    let second_tenant =
        make_tenant(&pool, &format!("verified-second-tenant-{}", Uuid::new_v4())).await;
    let (second_invitation_id, _) =
        create_email_invitation(&pool, second_tenant, inviter, &email).await;

    let visible = tenant_repo::list_user_invitations(
        &pool,
        claimant,
        ListTenantInvitations {
            limit: 100,
            offset: 0,
            state: Some(InvitationState::Pending),
        },
    )
    .await
    .expect("list invitations for verified address");
    assert_eq!(visible.total, 1);
    assert_eq!(visible.items.len(), 1);
    assert_eq!(visible.items[0].id, second_invitation_id);

    tenant_repo::accept_invitation(&pool, false, second_tenant, claimant)
        .await
        .expect("verified address accepts invitation");
}

#[tokio::test]
#[ignore]
async fn email_invitation_acceptance_works_with_a_single_connection_pool() {
    let setup_pool = common::pool().await;
    let inviter = make_entity(
        &setup_pool,
        &format!("single-connection-inviter-{}", Uuid::new_v4()),
    )
    .await;
    let invitee = make_entity(
        &setup_pool,
        &format!("single-connection-invitee-{}", Uuid::new_v4()),
    )
    .await;
    let email = format!("single-connection-{}@example.test", Uuid::new_v4());
    add_email(&setup_pool, invitee, &email).await;
    let tenant = make_tenant(
        &setup_pool,
        &format!("single-connection-tenant-{}", Uuid::new_v4()),
    )
    .await;
    let (_, token) = create_email_invitation(&setup_pool, tenant, inviter, &email).await;
    drop(setup_pool);

    let pool = atom_app::testing::single_connection_database().await;

    let accepted_tenant = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        tenant_repo::accept_invitation_token(&pool, false, &token, invitee),
    )
    .await
    .expect("accept must not wait for a second pool connection")
    .expect("accept email invitation");
    assert_eq!(accepted_tenant, tenant);
}

#[tokio::test]
#[ignore]
async fn reject_and_revoke_invitation_report_state_specific_errors() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("rr-inviter-{}", Uuid::new_v4())).await;
    let invitee = make_entity(&pool, &format!("rr-invitee-{}", Uuid::new_v4())).await;

    let missing_tenant = make_tenant(&pool, &format!("rr-missing-{}", Uuid::new_v4())).await;
    assert_err_contains(
        tenant_repo::reject_invitation(&pool, false, missing_tenant, invitee).await,
        "tenant invitation not found",
    );

    let accepted_tenant = make_tenant(&pool, &format!("rr-accepted-{}", Uuid::new_v4())).await;
    let accepted = insert_user_invitation(&pool, accepted_tenant, inviter, invitee).await;
    set_invitation_state(&pool, accepted, "accepted").await;
    assert_err_contains(
        tenant_repo::reject_invitation(&pool, false, accepted_tenant, invitee).await,
        "invitation already accepted",
    );

    let admin = common::signed_in(common::admin_id());
    let revoked_tenant = make_tenant(&pool, &format!("rr-revoked-{}", Uuid::new_v4())).await;
    let revoked = insert_user_invitation(&pool, revoked_tenant, inviter, invitee).await;
    set_invitation_state(&pool, revoked, "revoked").await;
    assert_err_contains(
        tenant_repo::revoke_invitation_by_id(&pool, false, revoked_tenant, &admin, revoked).await,
        "invitation already revoked",
    );

    assert_err_contains(
        tenant_repo::revoke_invitation_by_id(&pool, false, revoked_tenant, &admin, Uuid::new_v4())
            .await,
        "tenant invitation not found",
    );
}

#[tokio::test]
#[ignore]
async fn reinviting_existing_invitee_keeps_the_emailed_token_valid() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("reinvite-inviter-{}", Uuid::new_v4())).await;
    let invitee = make_entity(&pool, &format!("reinvite-invitee-{}", Uuid::new_v4())).await;
    let email = format!("reinvite-{}@example.test", Uuid::new_v4());
    add_email(&pool, invitee, &email).await;
    let tenant = make_tenant(&pool, &format!("reinvite-tenant-{}", Uuid::new_v4())).await;

    let (first_id, _first_token) = create_email_invitation(&pool, tenant, inviter, &email).await;
    // Inviting the same person again for the same tenant hits create_invitation's
    // UPDATE branch (there's already a row matching on invitee_email), reusing
    // that row's id rather than inserting a new one.
    let (second_id, second_token) = create_email_invitation(&pool, tenant, inviter, &email).await;
    assert_eq!(
        first_id, second_id,
        "re-inviting the same person should reuse their existing invitation row"
    );

    // The freshly emailed (second) token must resolve to that row.
    let accepted_tenant =
        tenant_repo::accept_invitation_token(&pool, false, &second_token, invitee)
            .await
            .expect("accept the just-sent invitation token");
    assert_eq!(accepted_tenant, tenant);

    // The superseded first token pointed at the same row id but an old
    // secret, so it now fails signature verification rather than the row
    // itself being unreachable — a stale link errors clearly instead of
    // reporting "invitation not found" for a link that was never sent.
    let inviter2 = make_entity(&pool, &format!("reinvite-inviter2-{}", Uuid::new_v4())).await;
    let invitee2 = make_entity(&pool, &format!("reinvite-invitee2-{}", Uuid::new_v4())).await;
    let email2 = format!("reinvite2-{}@example.test", Uuid::new_v4());
    add_email(&pool, invitee2, &email2).await;
    let tenant2 = make_tenant(&pool, &format!("reinvite-tenant2-{}", Uuid::new_v4())).await;
    let (_, stale_token) = create_email_invitation(&pool, tenant2, inviter2, &email2).await;
    let (_, _fresh_token) = create_email_invitation(&pool, tenant2, inviter2, &email2).await;
    assert_err_contains(
        tenant_repo::accept_invitation_token(&pool, false, &stale_token, invitee2).await,
        "invalid invitation token",
    );
}

#[tokio::test]
#[ignore]
async fn expired_invitations_are_excluded_from_the_pending_filter() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("expiry-inviter-{}", Uuid::new_v4())).await;
    let invitee = make_entity(&pool, &format!("expiry-invitee-{}", Uuid::new_v4())).await;
    let tenant = make_tenant(&pool, &format!("expiry-tenant-{}", Uuid::new_v4())).await;

    let still_pending = insert_user_invitation(&pool, tenant, inviter, invitee).await;
    let other_invitee = make_entity(&pool, &format!("expiry-invitee2-{}", Uuid::new_v4())).await;
    let expired = insert_user_invitation(&pool, tenant, inviter, other_invitee).await;
    set_invitation_state(&pool, expired, "expired").await;

    let pending = tenant_repo::list_tenant_invitations(
        &pool,
        tenant,
        ListTenantInvitations {
            limit: 100,
            offset: 0,
            state: Some(InvitationState::Pending),
        },
    )
    .await
    .expect("list pending invitations");

    assert_eq!(
        pending.total, 1,
        "expired invitation must not count toward the pending total"
    );
    assert_eq!(
        pending.items.len(),
        1,
        "expired invitation must not appear in the pending list"
    );
    assert_eq!(pending.items[0].id, still_pending);
    assert!(
        pending.items.iter().all(|item| item.id != expired),
        "expired invitation leaked into the pending list"
    );

    let user_pending = tenant_repo::list_user_invitations(
        &pool,
        other_invitee,
        ListTenantInvitations {
            limit: 100,
            offset: 0,
            state: Some(InvitationState::Pending),
        },
    )
    .await
    .expect("list user's pending invitations");
    assert_eq!(
        user_pending.total, 0,
        "the expired invitee's own pending list must not include it either"
    );
    assert!(user_pending.items.is_empty());
}

/// What happens to an invitation is an event and an audit record, and so is a
/// refusal an event. Accepting also says that the tenant has a new member.
#[tokio::test]
#[ignore]
async fn invitations_are_recorded() {
    let pool = crate::common::pool().await;
    let w = World::start(pool.clone()).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    w.join(acme, ada, "admin").await;
    let (bob, bob_t) = w.person("bob").await;
    let ask = |token: String, what: String| {
        let w = &w;
        async move {
            let body = json!({ "query": format!("mutation {{ {what} }}") });
            let (_, answer) = w.send(Method::POST, "/graphql", &token, Some(body)).await;
            answer
        }
    };
    let invite = format!(
        r#"createTenantInvitation(tenantId: "{acme}", input: {{ inviteeUserId: "{bob}", roles: ["admin"] }}) {{ id }}"#
    );
    let invited = || async {
        let answer = ask(ada_t.clone(), invite.clone()).await;
        let id = &answer["data"]["createTenantInvitation"]["id"];
        id.as_str()
            .unwrap_or_else(|| panic!("{answer}"))
            .to_string()
    };

    // Bob manages nobody in Acme, and has no invitation yet.
    ask(bob_t.clone(), invite.clone()).await;
    let accept = format!(r#"acceptTenantInvitation(tenantId: "{acme}")"#);
    ask(bob_t.clone(), accept.clone()).await;
    let first = invited().await;
    let reject = format!(r#"rejectTenantInvitation(tenantId: "{acme}")"#);
    ask(bob_t.clone(), reject).await;
    // Inviting bob again renews the same invitation.
    assert_eq!(invited().await, first);
    let revoke = format!(r#"revokeTenantInvitation(tenantId: "{acme}", invitationId: "{first}")"#);
    ask(ada_t.clone(), revoke).await;
    invited().await;
    let answer = ask(bob_t.clone(), accept).await;
    assert_eq!(answer["data"]["acceptTenantInvitation"], true, "{answer}");

    let rows = |sql: &'static str, sqlite: &'static str| {
        let pool = &pool;
        async move {
            query_as::<(String, String, Uuid, Json<Value>)>(sql)
                .on_sqlite(sqlite)
                .bind(acme)
                .fetch_all(pool)
                .await
                .expect("events")
        }
    };
    let made = json!({ "invitation_id": first, "entity_id": bob, "roles": ["admin"] });
    let about = json!({ "invitation_id": first });
    let joined = json!({ "entity_id": bob, "roles": ["admin"] });
    let accepted = json!({ "invitation_id": first, "roles": ["admin"] });
    let done = [
        ("tenant_invitation.create", ada, &made),
        ("tenant_invitation.reject", bob, &about),
        ("tenant_invitation.create", ada, &made),
        ("tenant_invitation.revoke", ada, &about),
        ("tenant_invitation.create", ada, &made),
        ("tenant_member.add", bob, &joined),
        ("tenant_invitation.accept", bob, &accepted),
    ];
    let events = rows(
        "SELECT event, payload->>'outcome', actor_entity_id, payload->'details' FROM event_outbox
          WHERE tenant_id = $1 ORDER BY created_at, event DESC",
        "SELECT event, payload->>'outcome', actor_entity_id, payload->'details' FROM event_outbox
          WHERE tenant_id = $1 ORDER BY rowid",
    )
    .await;
    let names = |outcome: &str| -> Vec<_> {
        let such = events.iter().filter(|(_, o, ..)| o == outcome);
        such.map(|(event, ..)| event.as_str()).collect()
    };
    assert_eq!(names("deny"), ["tenant_invitation.create"]);
    assert_eq!(names("error"), ["tenant_invitation.accept"]);
    let allowed: Vec<_> = events
        .iter()
        .filter(|(_, outcome, ..)| outcome == "allow")
        .map(|(event, _, actor, details)| (event.as_str(), *actor, &details.0))
        .collect();
    assert_eq!(allowed, done);

    let audited = rows(
        "SELECT event, outcome, actor_entity_id, details FROM audit_logs
          WHERE tenant_id = $1 AND event LIKE 'tenant_invitation.%' ORDER BY created_at",
        "SELECT event, outcome, actor_entity_id, details FROM audit_logs
          WHERE tenant_id = $1 AND event LIKE 'tenant_invitation.%' ORDER BY rowid",
    )
    .await;
    let audited: Vec<_> = audited
        .iter()
        .map(|(event, _, actor, details)| (event.as_str(), *actor, &details.0))
        .collect();
    let invitations = done
        .iter()
        .filter(|(event, ..)| *event != "tenant_member.add");
    assert_eq!(audited, invitations.copied().collect::<Vec<_>>());
}

/// A mail server that takes every message; its port.
async fn mail_server() -> u16 {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listen");
    let port = listener.local_addr().expect("address").port();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let (read, mut write) = client.split();
            let mut lines = BufReader::new(read).lines();
            let mut body = false;
            let _ = write.write_all(b"220 ready\r\n").await;
            while let Ok(Some(line)) = lines.next_line().await {
                let answer: &[u8] = match line.as_str() {
                    "." => b"250 taken\r\n",
                    _ if body => continue,
                    "DATA" => b"354 go on\r\n",
                    "QUIT" => b"221 bye\r\n",
                    _ => b"250 fine\r\n",
                };
                body = line == "DATA";
                let _ = write.write_all(answer).await;
            }
        }
    });
    port
}

/// An invitation stands whatever becomes of its email, and says so to who made
/// it. Whoever reads it sees which tenant it is to.
#[tokio::test]
#[ignore]
async fn an_invitation_says_whether_its_email_went_out() {
    use atom::tenants::service::invitations;
    let pool = common::pool().await;
    let ada = make_entity(&pool, &format!("mail-ada-{}", Uuid::new_v4())).await;
    let name = format!("mail-{}", Uuid::new_v4());
    let tenant = make_tenant(&pool, &name).await;
    common::make_tenant_admin(&pool, ada, tenant).await;
    common::db::query("UPDATE tenants SET alias = $2 WHERE id = $1")
        .bind(tenant)
        .bind(&name)
        .execute(&pool)
        .await
        .expect("alias");
    let ada = common::signed_in(ada);
    let to =
        |invitee_user_id: Option<Uuid>, invitee_email: Option<String>| CreateTenantInvitation {
            invitee_user_id,
            invitee_email,
            roles: vec!["member".into()],
        };

    let taken = mail_server().await;
    // Port 1 is reserved and refuses at once.
    for (port, bypass, mailed) in [
        (Some(taken), false, true),
        (Some(1), false, false),
        (Some(1), true, false),
        (None, false, false),
        (None, true, false),
    ] {
        let world = World::start_with(pool.clone(), |config| {
            config.dev_allow_unverified_email_login = bypass;
            config.email_templates_dir =
                Some(concat!(env!("CARGO_MANIFEST_DIR"), "/../../email-templates").into());
            config.smtp = port.map(|port| atom::config::SmtpConfig {
                host: "127.0.0.1".into(),
                port,
                username: None,
                password: None,
                from: "atom@example.test".into(),
                tls: atom::config::SmtpTls::None,
            });
        })
        .await;
        let email = format!("mail-{}@example.test", Uuid::new_v4());
        let made = invitations::create(&world.state, &ada, tenant, to(None, Some(email.clone())))
            .await
            .expect("made");
        assert_eq!(made.mailed, Some(mailed), "{port:?} {bypass}");
        let page = ListTenantInvitations {
            limit: 1,
            offset: 0,
            state: None,
        };
        let listed = invitations::list(&world.state, &ada, tenant, page).await;
        let listed = listed.expect("listed").items.remove(0);
        assert_eq!(listed.invitee_email, Some(email));
        assert_eq!(listed.mailed, None);
    }

    // To somebody without an address nothing is sent.
    let world = World::start(pool.clone()).await;
    let bob = make_entity(&pool, &format!("mail-bob-{}", Uuid::new_v4())).await;
    let made = invitations::create(&world.state, &ada, tenant, to(Some(bob), None)).await;
    assert_eq!(made.expect("made").mailed, None);
    let page = ListTenantInvitations {
        limit: 20,
        offset: 0,
        state: None,
    };
    let mine = invitations::mine(&world.state, &common::signed_in(bob), page).await;
    let mine = mine.expect("bob's").items.remove(0);
    assert_eq!(
        (&mine.tenant_name, &mine.tenant_alias),
        (&name, &Some(name.clone()))
    );
}

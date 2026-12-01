//! DB-gated integration tests for `#121` tenant invitation state machine,
//! resend semantics, input consistency, and unverified-email safeguards.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m58_invitations_hygiene -- --ignored
//! ATOM_TEST_BACKEND=sqlite cargo test --test m58_invitations_hygiene -- --ignored
//! ```

mod common;

use atom::{
    db::Database,
    error::AppError,
    models::{
        enums::InvitationState,
        tenant::{CreateTenantInvitation, ListTenantInvitations},
    },
    tenants::repo::{self as tenant_repo, CreatedInvitation},
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

async fn make_entity(pool: &Database, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
        r#"INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')"#,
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
    crate::common::db::query(
        "INSERT INTO tenants (id, name) VALUES ($1, $2)",
        r#"INSERT INTO tenants (id, name) VALUES ($1, $2)"#,
    )
    .bind(id)
    .bind(name)
    .execute(pool)
    .await
    .expect("insert tenant");
    id
}

async fn add_verified_email(pool: &Database, entity_id: Uuid, email: &str) {
    crate::common::db::query(
        "INSERT INTO entity_emails (id, entity_id, email, verified_at) VALUES ($1, $2, $3, now())",
        r#"INSERT INTO entity_emails (id, entity_id, email, verified_at) VALUES ($1, $2, $3, now())"#,
    )
    .bind(Uuid::new_v4())
    .bind(entity_id)
    .bind(email)
    .execute(pool)
    .await
    .expect("insert verified entity email");
}

async fn add_unverified_email(pool: &Database, entity_id: Uuid, email: &str) {
    crate::common::db::query(
        "INSERT INTO entity_emails (id, entity_id, email) VALUES ($1, $2, $3)",
        r#"INSERT INTO entity_emails (id, entity_id, email) VALUES ($1, $2, $3)"#,
    )
    .bind(Uuid::new_v4())
    .bind(entity_id)
    .bind(email)
    .execute(pool)
    .await
    .expect("insert unverified entity email");
}

async fn invite(
    pool: &Database,
    tenant_id: Uuid,
    invited_by: Uuid,
    invitee_user_id: Option<Uuid>,
    invitee_email: Option<&str>,
    resend: bool,
) -> Result<CreatedInvitation, AppError> {
    tenant_repo::create_invitation(
        pool,
        tenant_id,
        invited_by,
        CreateTenantInvitation {
            invitee_user_id,
            invitee_email: invitee_email.map(str::to_string),
            role_id: None,
            resend,
            redirect_url: None,
        },
        3600,
    )
    .await
}

fn assert_conflict<T>(result: Result<T, AppError>, expected_substring: &str) {
    match result {
        Ok(_) => panic!("expected Conflict containing {expected_substring:?}"),
        Err(AppError::Conflict(msg)) => assert!(
            msg.contains(expected_substring),
            "expected Conflict containing {expected_substring:?}, got {msg:?}"
        ),
        Err(other) => panic!("expected Conflict containing {expected_substring:?}, got {other:?}"),
    }
}

fn assert_bad_request<T>(result: Result<T, AppError>, expected_substring: &str) {
    match result {
        Ok(_) => panic!("expected BadRequest containing {expected_substring:?}"),
        Err(AppError::BadRequest(msg)) => assert!(
            msg.contains(expected_substring),
            "expected BadRequest containing {expected_substring:?}, got {msg:?}"
        ),
        Err(other) => {
            panic!("expected BadRequest containing {expected_substring:?}, got {other:?}")
        }
    }
}

#[tokio::test]
#[ignore]
async fn pending_invitation_requires_resend_flag_and_resend_preserves_row_id() {
    let pool = common::pool().await;
    let inviter1 = make_entity(&pool, &format!("w2b-inviter1-{}", Uuid::new_v4())).await;
    let inviter2 = make_entity(&pool, &format!("w2b-inviter2-{}", Uuid::new_v4())).await;
    let invitee = make_entity(&pool, &format!("w2b-invitee-{}", Uuid::new_v4())).await;
    let email = format!("w2b-pending-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, invitee, &email).await;
    let tenant = make_tenant(&pool, &format!("w2b-pending-{}", Uuid::new_v4())).await;

    let first = invite(&pool, tenant, inviter1, None, Some(&email), false)
        .await
        .expect("initial invite");
    let first_token = first.token.clone().expect("initial token");

    // Duplicate send with resend=false must fail with 409 Conflict.
    assert_conflict(
        invite(&pool, tenant, inviter1, None, Some(&email), false).await,
        "pending invitation already exists",
    );
    assert_conflict(
        invite(&pool, tenant, inviter1, Some(invitee), None, false).await,
        "pending invitation already exists",
    );

    // Even if the pending invitation expired, it is still pending (not terminal):
    // resend=false conflicts, while resend=true refreshes the same row in place.
    crate::common::db::query(
        "UPDATE tenant_invitations SET expires_at = now() - interval '1 hour' WHERE id = $1",
        r#"UPDATE tenant_invitations SET expires_at = atom_ts_add(now(), -3600) WHERE id = $1"#,
    )
    .bind(first.invitation.id)
    .execute(&pool)
    .await
    .expect("expire pending invitation");

    assert_conflict(
        invite(&pool, tenant, inviter1, None, Some(&email), false).await,
        "pending invitation already exists",
    );

    let resent = invite(&pool, tenant, inviter2, None, Some(&email), true)
        .await
        .expect("resend expired pending invitation");
    assert_eq!(resent.invitation.id, first.invitation.id);
    assert_eq!(resent.invitation.created_at, first.invitation.created_at);
    assert_eq!(resent.invitation.invited_by, inviter2);
    assert!(resent.invitation.accepted_at.is_none());
    assert!(resent.invitation.rejected_at.is_none());
    assert!(resent.invitation.revoked_at.is_none());

    let resent_token = resent.token.expect("resent token");
    assert!(
        tenant_repo::accept_invitation_token(&pool, &first_token, invitee)
            .await
            .is_err(),
        "old token must be invalidated after resend"
    );
    let accepted_tenant = tenant_repo::accept_invitation_token(&pool, &resent_token, invitee)
        .await
        .expect("resent token must succeed");
    assert_eq!(accepted_tenant, tenant);

    // resend=true when no invitation exists at all inserts cleanly (idempotent send-or-resend).
    let fresh_tenant = make_tenant(&pool, &format!("w2b-resend-missing-{}", Uuid::new_v4())).await;
    let fresh_invitee = make_entity(&pool, &format!("w2b-fresh-invitee-{}", Uuid::new_v4())).await;
    let fresh_created = invite(
        &pool,
        fresh_tenant,
        inviter1,
        Some(fresh_invitee),
        None,
        true,
    )
    .await
    .expect("resend=true on missing invitation inserts cleanly");
    assert_eq!(
        fresh_created.invitation.invitee_user_id,
        Some(fresh_invitee)
    );
}

#[tokio::test]
#[ignore]
async fn resend_never_resurrects_terminal_invitations() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("w2b-term-inviter-{}", Uuid::new_v4())).await;

    // 1. Accepted invitation (even after member removal, so the active-member
    //    guard does not mask the terminal-invitation guard).
    let accepted_user = make_entity(&pool, &format!("w2b-acc-user-{}", Uuid::new_v4())).await;
    let accepted_email = format!("w2b-acc-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, accepted_user, &accepted_email).await;
    let accepted_tenant = make_tenant(&pool, &format!("w2b-acc-tenant-{}", Uuid::new_v4())).await;
    let acc_created = invite(
        &pool,
        accepted_tenant,
        inviter,
        None,
        Some(&accepted_email),
        false,
    )
    .await
    .expect("create accepted candidate");
    let acc_token = acc_created.token.expect("token");
    tenant_repo::accept_invitation_token(&pool, &acc_token, accepted_user)
        .await
        .expect("accept invitation");
    // Active member check rejects resend=true as 409 Conflict.
    assert_conflict(
        invite(
            &pool,
            accepted_tenant,
            inviter,
            None,
            Some(&accepted_email),
            true,
        )
        .await,
        "already an active member",
    );
    // Remove membership; historical accepted invitation must still reject resend=true.
    tenant_repo::remove_tenant_member(&pool, accepted_tenant, accepted_user)
        .await
        .expect("remove member");
    assert_conflict(
        invite(
            &pool,
            accepted_tenant,
            inviter,
            None,
            Some(&accepted_email),
            true,
        )
        .await,
        "invitation already accepted",
    );
    let accepted_at: Option<DateTime<Utc>> = crate::common::db::query_scalar(
        "SELECT accepted_at FROM tenant_invitations WHERE id = $1",
        r#"SELECT accepted_at FROM tenant_invitations WHERE id = $1"#,
    )
    .bind(acc_created.invitation.id)
    .fetch_one(&pool)
    .await
    .expect("accepted_at remains set");
    assert!(accepted_at.is_some());

    // 2. Rejected invitation must never be resurrected by resend=true.
    let rejected_user = make_entity(&pool, &format!("w2b-rej-user-{}", Uuid::new_v4())).await;
    let rejected_email = format!("w2b-rej-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, rejected_user, &rejected_email).await;
    let rejected_tenant = make_tenant(&pool, &format!("w2b-rej-tenant-{}", Uuid::new_v4())).await;
    let rej_created = invite(
        &pool,
        rejected_tenant,
        inviter,
        None,
        Some(&rejected_email),
        false,
    )
    .await
    .expect("create rejected candidate");
    tenant_repo::reject_invitation(&pool, rejected_tenant, rejected_user)
        .await
        .expect("reject invitation");
    assert_conflict(
        invite(
            &pool,
            rejected_tenant,
            inviter,
            None,
            Some(&rejected_email),
            true,
        )
        .await,
        "invitation already rejected",
    );
    let rejected_at: Option<DateTime<Utc>> = crate::common::db::query_scalar(
        "SELECT rejected_at FROM tenant_invitations WHERE id = $1",
        r#"SELECT rejected_at FROM tenant_invitations WHERE id = $1"#,
    )
    .bind(rej_created.invitation.id)
    .fetch_one(&pool)
    .await
    .expect("rejected_at remains set");
    assert!(rejected_at.is_some());

    // 3. Revoked invitation must never be resurrected by resend=true.
    let revoked_user = make_entity(&pool, &format!("w2b-rev-user-{}", Uuid::new_v4())).await;
    let revoked_email = format!("w2b-rev-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, revoked_user, &revoked_email).await;
    let revoked_tenant = make_tenant(&pool, &format!("w2b-rev-tenant-{}", Uuid::new_v4())).await;
    let rev_created = invite(
        &pool,
        revoked_tenant,
        inviter,
        None,
        Some(&revoked_email),
        false,
    )
    .await
    .expect("create revoked candidate");
    tenant_repo::revoke_invitation_by_id(&pool, revoked_tenant, rev_created.invitation.id)
        .await
        .expect("revoke invitation");
    assert_conflict(
        invite(
            &pool,
            revoked_tenant,
            inviter,
            None,
            Some(&revoked_email),
            true,
        )
        .await,
        "invitation already revoked",
    );
    let revoked_at: Option<DateTime<Utc>> = crate::common::db::query_scalar(
        "SELECT revoked_at FROM tenant_invitations WHERE id = $1",
        r#"SELECT revoked_at FROM tenant_invitations WHERE id = $1"#,
    )
    .bind(rev_created.invitation.id)
    .fetch_one(&pool)
    .await
    .expect("revoked_at remains set");
    assert!(revoked_at.is_some());
}

#[tokio::test]
#[ignore]
async fn reinvite_after_rejected_or_revoked_inserts_fresh_row_preserving_history() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("w2b-reinv-inviter-{}", Uuid::new_v4())).await;

    // Rejected -> fresh invitation with resend=false
    let rej_user = make_entity(&pool, &format!("w2b-reinv-rej-{}", Uuid::new_v4())).await;
    let rej_email = format!("w2b-reinv-rej-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, rej_user, &rej_email).await;
    let rej_tenant = make_tenant(&pool, &format!("w2b-reinv-rej-t-{}", Uuid::new_v4())).await;

    let first_rej = invite(&pool, rej_tenant, inviter, None, Some(&rej_email), false)
        .await
        .expect("first invite before reject");
    tenant_repo::reject_invitation(&pool, rej_tenant, rej_user)
        .await
        .expect("reject first invite");

    let second_rej = invite(&pool, rej_tenant, inviter, None, Some(&rej_email), false)
        .await
        .expect("fresh invite after reject");
    assert_ne!(
        second_rej.invitation.id, first_rej.invitation.id,
        "fresh invitation after reject must allocate a new row id"
    );

    let rej_row_count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenant_invitations WHERE tenant_id = $1",
        r#"SELECT COUNT(*) FROM tenant_invitations WHERE tenant_id = $1"#,
    )
    .bind(rej_tenant)
    .fetch_one(&pool)
    .await
    .expect("count tenant invitations");
    assert_eq!(rej_row_count, 2, "old rejected row must be preserved");

    let old_rejected_at: Option<DateTime<Utc>> = crate::common::db::query_scalar(
        "SELECT rejected_at FROM tenant_invitations WHERE id = $1",
        r#"SELECT rejected_at FROM tenant_invitations WHERE id = $1"#,
    )
    .bind(first_rej.invitation.id)
    .fetch_one(&pool)
    .await
    .expect("old rejected_at");
    assert!(old_rejected_at.is_some());

    tenant_repo::accept_invitation(&pool, rej_tenant, rej_user)
        .await
        .expect("accepting fresh pending invite after prior rejection must succeed");

    // Revoked -> fresh invitation with resend=false
    let rev_user = make_entity(&pool, &format!("w2b-reinv-rev-{}", Uuid::new_v4())).await;
    let rev_email = format!("w2b-reinv-rev-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, rev_user, &rev_email).await;
    let rev_tenant = make_tenant(&pool, &format!("w2b-reinv-rev-t-{}", Uuid::new_v4())).await;

    let first_rev = invite(&pool, rev_tenant, inviter, None, Some(&rev_email), false)
        .await
        .expect("first invite before revoke");
    tenant_repo::revoke_invitation_by_id(&pool, rev_tenant, first_rev.invitation.id)
        .await
        .expect("revoke first invite");

    let second_rev = invite(&pool, rev_tenant, inviter, None, Some(&rev_email), false)
        .await
        .expect("fresh invite after revoke");
    assert_ne!(second_rev.invitation.id, first_rev.invitation.id);

    let rev_row_count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenant_invitations WHERE tenant_id = $1",
        r#"SELECT COUNT(*) FROM tenant_invitations WHERE tenant_id = $1"#,
    )
    .bind(rev_tenant)
    .fetch_one(&pool)
    .await
    .expect("count tenant invitations");
    assert_eq!(rev_row_count, 2, "old revoked row must be preserved");

    let second_rev_token = second_rev.token.expect("fresh token after revoke");
    let accepted_tenant = tenant_repo::accept_invitation_token(&pool, &second_rev_token, rev_user)
        .await
        .expect("accept fresh token after prior revoke");
    assert_eq!(accepted_tenant, rev_tenant);
}

#[tokio::test]
#[ignore]
async fn conflicting_pending_user_and_email_invitations_return_conflict() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("w2b-conflict-inv-{}", Uuid::new_v4())).await;
    let invitee = make_entity(&pool, &format!("w2b-conflict-u-{}", Uuid::new_v4())).await;
    let email = format!("w2b-conflict-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, invitee, &email).await;
    let tenant = make_tenant(&pool, &format!("w2b-conflict-t-{}", Uuid::new_v4())).await;

    // Seed two distinct pending rows: one matched by invitee_user_id, one by invitee_email.
    let user_row_id = Uuid::new_v4();
    crate::common::db::query(
        r#"INSERT INTO tenant_invitations (id, tenant_id, invitee_user_id, invited_by, expires_at)
           VALUES ($1, $2, $3, $4, now() + interval '1 hour')"#,
        r#"INSERT INTO tenant_invitations (id, tenant_id, invitee_user_id, invited_by, expires_at)
           VALUES ($1, $2, $3, $4, atom_ts_add(now(), 3600))"#,
    )
    .bind(user_row_id)
    .bind(tenant)
    .bind(invitee)
    .bind(inviter)
    .execute(&pool)
    .await
    .expect("insert user-keyed pending row");

    let email_row_id = Uuid::new_v4();
    crate::common::db::query(
        r#"INSERT INTO tenant_invitations (id, tenant_id, invitee_email, invited_by, expires_at)
           VALUES ($1, $2, $3, $4, now() + interval '1 hour')"#,
        r#"INSERT INTO tenant_invitations (id, tenant_id, invitee_email, invited_by, expires_at)
           VALUES ($1, $2, $3, $4, atom_ts_add(now(), 3600))"#,
    )
    .bind(email_row_id)
    .bind(tenant)
    .bind(&email)
    .bind(inviter)
    .execute(&pool)
    .await
    .expect("insert email-keyed pending row");

    assert_conflict(
        invite(&pool, tenant, inviter, Some(invitee), Some(&email), false).await,
        "conflicting pending invitations",
    );
    assert_conflict(
        invite(&pool, tenant, inviter, Some(invitee), Some(&email), true).await,
        "conflicting pending invitations",
    );

    let count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenant_invitations WHERE tenant_id = $1",
        r#"SELECT COUNT(*) FROM tenant_invitations WHERE tenant_id = $1"#,
    )
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .expect("count rows");
    assert_eq!(count, 2);
}

#[tokio::test]
#[ignore]
async fn mismatched_invitee_user_id_and_email_returns_bad_request() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("w2b-mm-inviter-{}", Uuid::new_v4())).await;
    let invitee = make_entity(&pool, &format!("w2b-mm-invitee-{}", Uuid::new_v4())).await;
    let canonical = format!("w2b-canonical-{}@example.test", Uuid::new_v4());
    let wrong_email = format!("w2b-wrong-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, invitee, &canonical).await;
    let tenant = make_tenant(&pool, &format!("w2b-mm-t-{}", Uuid::new_v4())).await;

    assert_bad_request(
        invite(&pool, tenant, inviter, None, None, false).await,
        "invitee_user_id or invitee_email is required",
    );
    assert_bad_request(
        invite(
            &pool,
            tenant,
            inviter,
            Some(invitee),
            Some(&wrong_email),
            false,
        )
        .await,
        "invitee_email does not match",
    );

    let upper_canonical = canonical.to_ascii_uppercase();
    let ok = invite(
        &pool,
        tenant,
        inviter,
        Some(invitee),
        Some(&upper_canonical),
        false,
    )
    .await
    .expect("case-insensitive matching email must succeed");
    assert_eq!(ok.invitation.invitee_user_id, Some(invitee));
    assert_eq!(
        ok.invitation.invitee_email.as_deref(),
        Some(canonical.as_str())
    );
}

#[tokio::test]
#[ignore]
async fn active_tenant_member_cannot_be_reinvited() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("w2b-mem-inv-{}", Uuid::new_v4())).await;
    let member = make_entity(&pool, &format!("w2b-mem-u-{}", Uuid::new_v4())).await;
    let email = format!("w2b-mem-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, member, &email).await;
    let tenant = make_tenant(&pool, &format!("w2b-mem-t-{}", Uuid::new_v4())).await;

    tenant_repo::add_tenant_member(&pool, tenant, member, None)
        .await
        .expect("add member");

    assert_conflict(
        invite(&pool, tenant, inviter, Some(member), None, false).await,
        "already an active member",
    );
    assert_conflict(
        invite(&pool, tenant, inviter, None, Some(&email), true).await,
        "already an active member",
    );
}

#[tokio::test]
#[ignore]
async fn unverified_email_cannot_accept_without_token_but_can_accept_with_token() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("w2b-unv-inv-{}", Uuid::new_v4())).await;
    let claimant = make_entity(&pool, &format!("w2b-unv-user-{}", Uuid::new_v4())).await;
    let email = format!("w2b-unv-{}@example.test", Uuid::new_v4());
    add_unverified_email(&pool, claimant, &email).await;
    let tenant = make_tenant(&pool, &format!("w2b-unv-t-{}", Uuid::new_v4())).await;

    let created = invite(&pool, tenant, inviter, None, Some(&email), false)
        .await
        .expect("create unverified email invite");
    assert_eq!(created.invitation.invitee_user_id, None);

    let listed = tenant_repo::list_user_invitations(
        &pool,
        claimant,
        ListTenantInvitations {
            limit: 50,
            offset: 0,
            state: Some(InvitationState::Pending),
        },
    )
    .await
    .expect("list user invitations");
    assert_eq!(listed.total, 0);

    let non_token_err = tenant_repo::accept_invitation(&pool, tenant, claimant)
        .await
        .expect_err("unverified email must not accept without token");
    assert!(matches!(non_token_err, AppError::NotFound(_)));

    let token = created.token.expect("invitation token");
    let accepted_tenant = tenant_repo::accept_invitation_token(&pool, &token, claimant)
        .await
        .expect("token proves mailbox ownership");
    assert_eq!(accepted_tenant, tenant);

    let verified_at: Option<DateTime<Utc>> = crate::common::db::query_scalar(
        "SELECT verified_at FROM entity_emails WHERE entity_id = $1",
        r#"SELECT verified_at FROM entity_emails WHERE entity_id = $1"#,
    )
    .bind(claimant)
    .fetch_one(&pool)
    .await
    .expect("verified_at");
    assert!(verified_at.is_some());
}

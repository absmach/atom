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
        enums::{InvitationState, TenantStatus},
        tenant::{CreateTenantInvitation, ListTenantInvitations},
    },
    tenants::repo::{self as tenant_repo, CreatedInvitation},
};
use chrono::{DateTime, Utc};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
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

fn assert_not_found<T: std::fmt::Debug>(result: Result<T, AppError>, expected_substring: &str) {
    match result {
        Ok(val) => panic!("expected NotFound containing {expected_substring:?}, got Ok({val:?})"),
        Err(AppError::NotFound(msg)) => assert!(
            msg.contains(expected_substring),
            "expected NotFound containing {expected_substring:?}, got {msg:?}"
        ),
        Err(other) => {
            panic!("expected NotFound containing {expected_substring:?}, got {other:?}")
        }
    }
}

async fn pg_race_pool(application_name: &str) -> Database {
    let database_url = std::env::var("DATABASE_URL").expect("DATABASE_URL");
    let connect_options: PgConnectOptions = database_url
        .parse()
        .expect("parse DATABASE_URL for race pool");
    PgPoolOptions::new()
        .max_connections(1)
        .connect_with(connect_options.application_name(application_name))
        .await
        .expect("connect race pool")
        .into()
}

async fn wait_for_application_lock(pool: &Database, application_name: &str) -> bool {
    for _ in 0..200 {
        let waiting = crate::common::db::query_scalar(
            "SELECT EXISTS(\
                 SELECT 1 FROM pg_stat_activity \
                 WHERE application_name = $1 AND wait_event_type = 'Lock'\
             )",
            r#"SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE application_name = $1 AND wait_event_type = 'Lock')"#,
        )
        .bind(application_name)
        .fetch_one(pool)
        .await
        .expect("inspect lock wait state");
        if waiting {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    false
}

#[tokio::test]
#[ignore]
async fn invitation_acceptance_locks_tenant_before_invitation_on_postgres() {
    // SQLite serializes write transactions up front via `BEGIN IMMEDIATE` and has
    // no per-row `FOR UPDATE` wait observable in `pg_stat_activity`.
    if atom::db::testing::is_sqlite() {
        return;
    }

    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("w2b-pg-lock-inviter-{}", Uuid::new_v4())).await;

    // Sub-case 1: `accept_invitation_token` must wait on `tenants` before locking `tenant_invitations`.
    let token_invitee = make_entity(&pool, &format!("w2b-pg-lock-tok-u-{}", Uuid::new_v4())).await;
    let email = format!("w2b-pg-lock-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, token_invitee, &email).await;
    let token_tenant = make_tenant(&pool, &format!("w2b-pg-lock-tok-t-{}", Uuid::new_v4())).await;
    let created = invite(&pool, token_tenant, inviter, None, Some(&email), false)
        .await
        .expect("create email invitation");
    let invitation_id = created.invitation.id;
    let token = created.token.expect("invitation token");

    let mut holder_tx = pool.begin().await.expect("begin holder tx");
    let locked_tenant: Uuid = crate::common::db::query_scalar(
        "SELECT id FROM tenants WHERE id = $1 FOR UPDATE",
        r#"SELECT id FROM tenants WHERE id = $1"#,
    )
    .locked()
    .bind(token_tenant)
    .fetch_one(&mut holder_tx)
    .await
    .expect("lock tenant row");
    assert_eq!(locked_tenant, token_tenant);

    let token_app_name = format!("atom-inv-token-lock-{}", invitation_id.simple());
    let token_race_pool = pg_race_pool(&token_app_name).await;
    let token_accept = tokio::spawn(async move {
        tenant_repo::accept_invitation_token(&token_race_pool, &token, token_invitee).await
    });

    assert!(
        wait_for_application_lock(&pool, &token_app_name).await,
        "accept_invitation_token did not block on tenant lock"
    );

    // While `accept_invitation_token` is blocked on `tenants`, `holder_tx` must be
    // able to lock `tenant_invitations` without waiting or deadlocking.
    let locked_invitation: Uuid = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        crate::common::db::query_scalar(
            "SELECT id FROM tenant_invitations WHERE id = $1 FOR UPDATE",
            r#"SELECT id FROM tenant_invitations WHERE id = $1"#,
        )
        .locked()
        .bind(invitation_id)
        .fetch_one(&mut holder_tx),
    )
    .await
    .expect("tenant_invitations lock must not block behind accept_invitation_token")
    .expect("lock tenant_invitations row");
    assert_eq!(locked_invitation, invitation_id);

    holder_tx.commit().await.expect("commit holder tx");

    let accepted_tenant = tokio::time::timeout(std::time::Duration::from_secs(5), token_accept)
        .await
        .expect("accept_invitation_token completes after tenant lock release")
        .expect("accept_invitation_token task")
        .expect("accept_invitation_token succeeds");
    assert_eq!(accepted_tenant, token_tenant);

    // Sub-case 2: `accept_invitation` must also lock `tenants` before `tenant_invitations`.
    let direct_invitee = make_entity(&pool, &format!("w2b-pg-lock-dir-u-{}", Uuid::new_v4())).await;
    let direct_tenant = make_tenant(&pool, &format!("w2b-pg-lock-dir-t-{}", Uuid::new_v4())).await;
    let direct_created = invite(
        &pool,
        direct_tenant,
        inviter,
        Some(direct_invitee),
        None,
        false,
    )
    .await
    .expect("create direct invitation");
    let direct_inv_id = direct_created.invitation.id;

    let mut direct_holder_tx = pool.begin().await.expect("begin direct holder tx");
    let locked_direct_tenant: Uuid = crate::common::db::query_scalar(
        "SELECT id FROM tenants WHERE id = $1 FOR UPDATE",
        r#"SELECT id FROM tenants WHERE id = $1"#,
    )
    .locked()
    .bind(direct_tenant)
    .fetch_one(&mut direct_holder_tx)
    .await
    .expect("lock direct tenant row");
    assert_eq!(locked_direct_tenant, direct_tenant);

    let direct_app_name = format!("atom-inv-direct-lock-{}", direct_inv_id.simple());
    let direct_race_pool = pg_race_pool(&direct_app_name).await;
    let direct_accept = tokio::spawn(async move {
        tenant_repo::accept_invitation(&direct_race_pool, direct_tenant, direct_invitee).await
    });

    assert!(
        wait_for_application_lock(&pool, &direct_app_name).await,
        "accept_invitation did not block on tenant lock"
    );

    let locked_direct_inv: Uuid = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        crate::common::db::query_scalar(
            "SELECT id FROM tenant_invitations WHERE id = $1 FOR UPDATE",
            r#"SELECT id FROM tenant_invitations WHERE id = $1"#,
        )
        .locked()
        .bind(direct_inv_id)
        .fetch_one(&mut direct_holder_tx),
    )
    .await
    .expect("tenant_invitations lock must not block behind accept_invitation")
    .expect("lock direct tenant_invitations row");
    assert_eq!(locked_direct_inv, direct_inv_id);

    direct_holder_tx
        .commit()
        .await
        .expect("commit direct holder tx");

    tokio::time::timeout(std::time::Duration::from_secs(5), direct_accept)
        .await
        .expect("accept_invitation completes after tenant lock release")
        .expect("accept_invitation task")
        .expect("accept_invitation succeeds");
}

#[tokio::test]
#[ignore]
async fn concurrent_resend_and_accept_serialize_without_deadlock() {
    let pool = common::pool().await;
    let inviter1 = make_entity(&pool, &format!("w2b-conc-inv1-{}", Uuid::new_v4())).await;
    let inviter2 = make_entity(&pool, &format!("w2b-conc-inv2-{}", Uuid::new_v4())).await;

    // 1. Concurrent `create_invitation(..., resend: true)` vs `accept_invitation_token`.
    for trial in 0..12 {
        let invitee =
            make_entity(&pool, &format!("w2b-conc-tok-u-{trial}-{}", Uuid::new_v4())).await;
        let email = format!("w2b-conc-tok-{trial}-{}@example.test", Uuid::new_v4());
        add_verified_email(&pool, invitee, &email).await;
        let tenant =
            make_tenant(&pool, &format!("w2b-conc-tok-t-{trial}-{}", Uuid::new_v4())).await;

        let created = invite(&pool, tenant, inviter1, None, Some(&email), false)
            .await
            .expect("create initial email invitation");
        let token = created.token.expect("initial token");

        let (resend_res, accept_res) = tokio::join!(
            invite(&pool, tenant, inviter2, None, Some(&email), true),
            tenant_repo::accept_invitation_token(&pool, &token, invitee),
        );

        match (resend_res, accept_res) {
            (Err(AppError::Conflict(_)), Ok(accepted_tenant)) => {
                assert_eq!(accepted_tenant, tenant);
            }
            (Ok(resent), Err(AppError::BadRequest(msg))) => {
                assert!(
                    msg.contains("invalid invitation token"),
                    "unexpected BadRequest from stale token accept on trial {trial}: {msg}"
                );
                let resent_token = resent.token.expect("resent token");
                let accepted_tenant =
                    tenant_repo::accept_invitation_token(&pool, &resent_token, invitee)
                        .await
                        .expect("resent token must succeed after serialized resend");
                assert_eq!(accepted_tenant, tenant);
            }
            (resend_other, accept_other) => {
                let resend_summary = resend_other.map(|c| c.invitation.id);
                panic!(
                    "unexpected concurrent token resend/accept outcome on trial {trial}: resend={resend_summary:?}, accept={accept_other:?}"
                );
            }
        }
    }

    // 2. Concurrent `create_invitation(..., resend: true)` vs `accept_invitation`.
    for trial in 0..12 {
        let invitee =
            make_entity(&pool, &format!("w2b-conc-dir-u-{trial}-{}", Uuid::new_v4())).await;
        let tenant =
            make_tenant(&pool, &format!("w2b-conc-dir-t-{trial}-{}", Uuid::new_v4())).await;

        invite(&pool, tenant, inviter1, Some(invitee), None, false)
            .await
            .expect("create initial direct invitation");

        let (resend_res, accept_res) = tokio::join!(
            invite(&pool, tenant, inviter2, Some(invitee), None, true),
            tenant_repo::accept_invitation(&pool, tenant, invitee),
        );

        match (resend_res, accept_res) {
            (Err(AppError::Conflict(_)), Ok(())) | (Ok(_), Ok(())) => {}
            (resend_other, accept_other) => {
                let resend_summary = resend_other.map(|c| c.invitation.id);
                panic!(
                    "unexpected concurrent direct resend/accept outcome on trial {trial}: resend={resend_summary:?}, accept={accept_other:?}"
                );
            }
        }
    }
}

#[tokio::test]
#[ignore]
async fn accept_invitation_and_token_reject_inactive_and_soft_deleted_tenants() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("w2b-inact-inv-{}", Uuid::new_v4())).await;

    // 1. Inactive tenant rejects both `accept_invitation_token` and `accept_invitation`.
    let inactive_tenant = make_tenant(&pool, &format!("w2b-inact-t-{}", Uuid::new_v4())).await;
    let inactive_tok_user = make_entity(&pool, &format!("w2b-inact-tu-{}", Uuid::new_v4())).await;
    let inactive_email = format!("w2b-inact-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, inactive_tok_user, &inactive_email).await;
    let inactive_tok_inv = invite(
        &pool,
        inactive_tenant,
        inviter,
        None,
        Some(&inactive_email),
        false,
    )
    .await
    .expect("create inactive tenant token invitation");
    let inactive_token = inactive_tok_inv.token.expect("inactive token");

    let inactive_dir_user = make_entity(&pool, &format!("w2b-inact-du-{}", Uuid::new_v4())).await;
    let inactive_dir_inv = invite(
        &pool,
        inactive_tenant,
        inviter,
        Some(inactive_dir_user),
        None,
        false,
    )
    .await
    .expect("create inactive tenant direct invitation");

    tenant_repo::change_tenant_status(&pool, inactive_tenant, TenantStatus::Inactive, None)
        .await
        .expect("deactivate tenant");

    assert_not_found(
        tenant_repo::accept_invitation_token(&pool, &inactive_token, inactive_tok_user).await,
        "active tenant",
    );
    assert_not_found(
        tenant_repo::accept_invitation(&pool, inactive_tenant, inactive_dir_user).await,
        "active tenant",
    );

    let inactive_accepted_count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenant_invitations WHERE id IN ($1, $2) AND accepted_at IS NOT NULL",
        r#"SELECT COUNT(*) FROM tenant_invitations WHERE id IN ($1, $2) AND accepted_at IS NOT NULL"#,
    )
    .bind(inactive_tok_inv.invitation.id)
    .bind(inactive_dir_inv.invitation.id)
    .fetch_one(&pool)
    .await
    .expect("count inactive accepted invitations");
    assert_eq!(inactive_accepted_count, 0);

    let inactive_memberships: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenant_memberships WHERE tenant_id = $1",
        r#"SELECT COUNT(*) FROM tenant_memberships WHERE tenant_id = $1"#,
    )
    .bind(inactive_tenant)
    .fetch_one(&pool)
    .await
    .expect("count inactive memberships");
    assert_eq!(inactive_memberships, 0);

    // 2. Soft-deleted tenant rejects both `accept_invitation_token` and `accept_invitation`.
    let deleted_tenant = make_tenant(&pool, &format!("w2b-del-t-{}", Uuid::new_v4())).await;
    let deleted_tok_user = make_entity(&pool, &format!("w2b-del-tu-{}", Uuid::new_v4())).await;
    let deleted_email = format!("w2b-del-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, deleted_tok_user, &deleted_email).await;
    let deleted_tok_inv = invite(
        &pool,
        deleted_tenant,
        inviter,
        None,
        Some(&deleted_email),
        false,
    )
    .await
    .expect("create deleted tenant token invitation");
    let deleted_token = deleted_tok_inv.token.expect("deleted token");

    let deleted_dir_user = make_entity(&pool, &format!("w2b-del-du-{}", Uuid::new_v4())).await;
    let deleted_dir_inv = invite(
        &pool,
        deleted_tenant,
        inviter,
        Some(deleted_dir_user),
        None,
        false,
    )
    .await
    .expect("create deleted tenant direct invitation");

    tenant_repo::soft_delete_tenant(&pool, deleted_tenant, None)
        .await
        .expect("soft delete tenant");

    assert_not_found(
        tenant_repo::accept_invitation_token(&pool, &deleted_token, deleted_tok_user).await,
        "active tenant",
    );
    assert_not_found(
        tenant_repo::accept_invitation(&pool, deleted_tenant, deleted_dir_user).await,
        "active tenant",
    );

    let deleted_accepted_count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenant_invitations WHERE id IN ($1, $2) AND accepted_at IS NOT NULL",
        r#"SELECT COUNT(*) FROM tenant_invitations WHERE id IN ($1, $2) AND accepted_at IS NOT NULL"#,
    )
    .bind(deleted_tok_inv.invitation.id)
    .bind(deleted_dir_inv.invitation.id)
    .fetch_one(&pool)
    .await
    .expect("count deleted accepted invitations");
    assert_eq!(deleted_accepted_count, 0);

    let deleted_memberships: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenant_memberships WHERE tenant_id = $1",
        r#"SELECT COUNT(*) FROM tenant_memberships WHERE tenant_id = $1"#,
    )
    .bind(deleted_tenant)
    .fetch_one(&pool)
    .await
    .expect("count deleted memberships");
    assert_eq!(deleted_memberships, 0);
}

async fn make_tenant_entity(pool: &Database, name: &str, tenant_id: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'human', $2, $3, 'active')",
        r#"INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'human', $2, $3, 'active')"#,
    )
    .bind(id)
    .bind(name)
    .bind(tenant_id)
    .execute(pool)
    .await
    .expect("insert tenant entity");
    id
}

async fn make_tenant_role(pool: &Database, name: &str, tenant_id: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO roles (id, name, tenant_id) VALUES ($1, $2, $3)",
        r#"INSERT INTO roles (id, name, tenant_id) VALUES ($1, $2, $3)"#,
    )
    .bind(id)
    .bind(name)
    .bind(tenant_id)
    .execute(pool)
    .await
    .expect("insert tenant role");
    id
}

async fn make_ordered_tenant_pair(pool: &Database, prefix: &str) -> (Uuid, Uuid) {
    let a = make_tenant(pool, &format!("{prefix}-a-{}", Uuid::new_v4())).await;
    let b = make_tenant(pool, &format!("{prefix}-b-{}", Uuid::new_v4())).await;
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

async fn invite_with_role(
    pool: &Database,
    tenant_id: Uuid,
    invited_by: Uuid,
    invitee_user_id: Option<Uuid>,
    invitee_email: Option<&str>,
    role_id: Option<Uuid>,
    resend: bool,
) -> Result<CreatedInvitation, AppError> {
    tenant_repo::create_invitation(
        pool,
        tenant_id,
        invited_by,
        CreateTenantInvitation {
            invitee_user_id,
            invitee_email: invitee_email.map(str::to_string),
            role_id,
            resend,
            redirect_url: None,
        },
        3600,
    )
    .await
}

#[tokio::test]
#[ignore]
async fn cross_tenant_entity_and_role_invitation_acceptance() {
    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("w2b-xt-inviter-{}", Uuid::new_v4())).await;
    let (t0, t1) = make_ordered_tenant_pair(&pool, "w2b-xt").await;
    assert!(t0 < t1);

    let role_in_t1 = make_tenant_role(&pool, &format!("w2b-xt-r1-{}", Uuid::new_v4()), t1).await;
    let role_in_t0 = make_tenant_role(&pool, &format!("w2b-xt-r0-{}", Uuid::new_v4()), t0).await;

    // 1. Cross-tenant entity (owned by t0 < t1) accepts token invitation into t1 (role_id = None).
    let tok_entity_no_role =
        make_tenant_entity(&pool, &format!("w2b-xt-tok-nr-{}", Uuid::new_v4()), t0).await;
    let tok_no_role_email = format!("w2b-xt-tok-nr-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, tok_entity_no_role, &tok_no_role_email).await;
    let tok_no_role_inv = invite_with_role(
        &pool,
        t1,
        inviter,
        None,
        Some(&tok_no_role_email),
        None,
        false,
    )
    .await
    .expect("create cross-tenant token invite without role");
    let accepted = tenant_repo::accept_invitation_token(
        &pool,
        tok_no_role_inv.token.as_deref().expect("token"),
        tok_entity_no_role,
    )
    .await
    .expect("accept cross-tenant token invite without role");
    assert_eq!(accepted, t1);

    // 2. Cross-tenant entity (owned by t0 < t1) accepts token invitation into t1 with role_in_t1.
    let tok_entity_with_role =
        make_tenant_entity(&pool, &format!("w2b-xt-tok-r-{}", Uuid::new_v4()), t0).await;
    let tok_role_email = format!("w2b-xt-tok-r-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, tok_entity_with_role, &tok_role_email).await;
    let tok_role_inv = invite_with_role(
        &pool,
        t1,
        inviter,
        None,
        Some(&tok_role_email),
        Some(role_in_t1),
        false,
    )
    .await
    .expect("create cross-tenant token invite with role");
    let accepted = tenant_repo::accept_invitation_token(
        &pool,
        tok_role_inv.token.as_deref().expect("token"),
        tok_entity_with_role,
    )
    .await
    .expect("accept cross-tenant token invite with role");
    assert_eq!(accepted, t1);

    let tok_role_assignments: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM role_assignments WHERE tenant_id = $1 AND subject_id = $2 AND role_id = $3",
        r#"SELECT COUNT(*) FROM role_assignments WHERE tenant_id = $1 AND subject_id = $2 AND role_id = $3"#,
    )
    .bind(t1)
    .bind(tok_entity_with_role)
    .bind(role_in_t1)
    .fetch_one(&pool)
    .await
    .expect("count token cross-tenant role assignments");
    assert_eq!(tok_role_assignments, 1);

    // 3. Cross-tenant entity (owned by t0 < t1) accepts direct invitation into t1 with role_in_t1.
    let dir_entity =
        make_tenant_entity(&pool, &format!("w2b-xt-dir-r-{}", Uuid::new_v4()), t0).await;
    invite_with_role(
        &pool,
        t1,
        inviter,
        Some(dir_entity),
        None,
        Some(role_in_t1),
        false,
    )
    .await
    .expect("create cross-tenant direct invite with role");
    tenant_repo::accept_invitation(&pool, t1, dir_entity)
        .await
        .expect("accept cross-tenant direct invite with role");

    let dir_role_assignments: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM role_assignments WHERE tenant_id = $1 AND subject_id = $2 AND role_id = $3",
        r#"SELECT COUNT(*) FROM role_assignments WHERE tenant_id = $1 AND subject_id = $2 AND role_id = $3"#,
    )
    .bind(t1)
    .bind(dir_entity)
    .bind(role_in_t1)
    .fetch_one(&pool)
    .await
    .expect("count direct cross-tenant role assignments");
    assert_eq!(dir_role_assignments, 1);

    // 4. Cross-tenant invalid role_id (in t0 < t1) rejects cleanly and rolls back atomically.
    let bad_role_tok_user = make_entity(&pool, &format!("w2b-xt-bad-tu-{}", Uuid::new_v4())).await;
    let bad_role_email = format!("w2b-xt-bad-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, bad_role_tok_user, &bad_role_email).await;
    let bad_role_tok_inv = invite_with_role(
        &pool,
        t1,
        inviter,
        None,
        Some(&bad_role_email),
        Some(role_in_t0),
        false,
    )
    .await
    .expect("create invite with cross-tenant role");
    assert_bad_request(
        tenant_repo::accept_invitation_token(
            &pool,
            bad_role_tok_inv.token.as_deref().expect("token"),
            bad_role_tok_user,
        )
        .await,
        "role assignment tenantId must match role tenantId",
    );

    let bad_role_dir_user = make_entity(&pool, &format!("w2b-xt-bad-du-{}", Uuid::new_v4())).await;
    let bad_role_dir_inv = invite_with_role(
        &pool,
        t1,
        inviter,
        Some(bad_role_dir_user),
        None,
        Some(role_in_t0),
        false,
    )
    .await
    .expect("create direct invite with cross-tenant role");
    assert_bad_request(
        tenant_repo::accept_invitation(&pool, t1, bad_role_dir_user).await,
        "role assignment tenantId must match role tenantId",
    );

    let bad_accepted_count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenant_invitations WHERE id IN ($1, $2) AND accepted_at IS NOT NULL",
        r#"SELECT COUNT(*) FROM tenant_invitations WHERE id IN ($1, $2) AND accepted_at IS NOT NULL"#,
    )
    .bind(bad_role_tok_inv.invitation.id)
    .bind(bad_role_dir_inv.invitation.id)
    .fetch_one(&pool)
    .await
    .expect("count rejected cross-tenant role acceptances");
    assert_eq!(bad_accepted_count, 0);

    let bad_memberships: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenant_memberships WHERE tenant_id = $1 AND entity_id IN ($2, $3)",
        r#"SELECT COUNT(*) FROM tenant_memberships WHERE tenant_id = $1 AND entity_id IN ($2, $3)"#,
    )
    .bind(t1)
    .bind(bad_role_tok_user)
    .bind(bad_role_dir_user)
    .fetch_one(&pool)
    .await
    .expect("count rolled back memberships");
    assert_eq!(bad_memberships, 0);

    // 5. Concurrent cross-tenant invitation acceptance vs `add_tenant_member` (locking T0 -> T1)
    //    must complete without deadlock.
    for trial in 0..8 {
        let (ct0, ct1) = make_ordered_tenant_pair(&pool, &format!("w2b-xt-conc-{trial}")).await;
        let role_ct1 = make_tenant_role(
            &pool,
            &format!("w2b-xt-conc-r-{trial}-{}", Uuid::new_v4()),
            ct1,
        )
        .await;
        let inv_entity = make_tenant_entity(
            &pool,
            &format!("w2b-xt-conc-u1-{trial}-{}", Uuid::new_v4()),
            ct0,
        )
        .await;
        let mem_entity = make_tenant_entity(
            &pool,
            &format!("w2b-xt-conc-u2-{trial}-{}", Uuid::new_v4()),
            ct0,
        )
        .await;
        let inv_email = format!("w2b-xt-conc-{trial}-{}@example.test", Uuid::new_v4());
        add_verified_email(&pool, inv_entity, &inv_email).await;
        let created = invite_with_role(
            &pool,
            ct1,
            inviter,
            None,
            Some(&inv_email),
            Some(role_ct1),
            false,
        )
        .await
        .expect("create concurrent cross-tenant invite");
        let token = created.token.expect("token");

        let (accept_res, add_res) = tokio::join!(
            tenant_repo::accept_invitation_token(&pool, &token, inv_entity),
            tenant_repo::add_tenant_member(&pool, ct1, mem_entity, Some(role_ct1)),
        );
        assert_eq!(accept_res.expect("accept cross-tenant token"), ct1);
        add_res.expect("add cross-tenant member");
    }

    // 6. Inactive owning tenant (t0) rejects cross-tenant entity acceptance cleanly.
    let (it0, it1) = make_ordered_tenant_pair(&pool, "w2b-xt-inact").await;
    let inact_tok_user =
        make_tenant_entity(&pool, &format!("w2b-xt-inact-tu-{}", Uuid::new_v4()), it0).await;
    let inact_email = format!("w2b-xt-inact-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, inact_tok_user, &inact_email).await;
    let inact_tok_inv =
        invite_with_role(&pool, it1, inviter, None, Some(&inact_email), None, false)
            .await
            .expect("create inactive owning-tenant token invite");

    let inact_dir_user =
        make_tenant_entity(&pool, &format!("w2b-xt-inact-du-{}", Uuid::new_v4()), it0).await;
    let inact_dir_inv =
        invite_with_role(&pool, it1, inviter, Some(inact_dir_user), None, None, false)
            .await
            .expect("create inactive owning-tenant direct invite");

    tenant_repo::change_tenant_status(&pool, it0, TenantStatus::Inactive, None)
        .await
        .expect("deactivate owning tenant");

    assert_not_found(
        tenant_repo::accept_invitation_token(
            &pool,
            inact_tok_inv.token.as_deref().expect("token"),
            inact_tok_user,
        )
        .await,
        "active tenant",
    );
    assert_not_found(
        tenant_repo::accept_invitation(&pool, it1, inact_dir_user).await,
        "active tenant",
    );

    let inact_accepted: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenant_invitations WHERE id IN ($1, $2) AND accepted_at IS NOT NULL",
        r#"SELECT COUNT(*) FROM tenant_invitations WHERE id IN ($1, $2) AND accepted_at IS NOT NULL"#,
    )
    .bind(inact_tok_inv.invitation.id)
    .bind(inact_dir_inv.invitation.id)
    .fetch_one(&pool)
    .await
    .expect("count inactive owning tenant accepted invitations");
    assert_eq!(inact_accepted, 0);
}

#[tokio::test]
#[ignore]
async fn cross_tenant_invitation_acceptance_locks_tenants_in_ascending_uuid_order_on_postgres() {
    if atom::db::testing::is_sqlite() {
        return;
    }

    let pool = common::pool().await;
    let inviter = make_entity(&pool, &format!("w2b-xt-pg-inv-{}", Uuid::new_v4())).await;
    let (t0, t1) = make_ordered_tenant_pair(&pool, "w2b-xt-pg").await;
    assert!(t0 < t1);
    let role_in_t1 = make_tenant_role(&pool, &format!("w2b-xt-pg-r1-{}", Uuid::new_v4()), t1).await;
    let role_in_t0 = make_tenant_role(&pool, &format!("w2b-xt-pg-r0-{}", Uuid::new_v4()), t0).await;

    // 1. `accept_invitation_token` on t1 for entity owned by t0 (t0 < t1) must lock t0 before t1.
    let tok_entity =
        make_tenant_entity(&pool, &format!("w2b-xt-pg-tu-{}", Uuid::new_v4()), t0).await;
    let tok_email = format!("w2b-xt-pg-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, tok_entity, &tok_email).await;
    let tok_inv = invite_with_role(&pool, t1, inviter, None, Some(&tok_email), None, false)
        .await
        .expect("create cross-tenant token invitation");
    let tok_inv_id = tok_inv.invitation.id;
    let tok_secret = tok_inv.token.expect("token");

    let mut holder_tx = pool.begin().await.expect("begin holder tx");
    let locked_t0: Uuid = crate::common::db::query_scalar(
        "SELECT id FROM tenants WHERE id = $1 FOR UPDATE",
        r#"SELECT id FROM tenants WHERE id = $1"#,
    )
    .locked()
    .bind(t0)
    .fetch_one(&mut holder_tx)
    .await
    .expect("lock t0");
    assert_eq!(locked_t0, t0);

    let app_name = format!("atom-xt-tok-u-{}", tok_inv_id.simple());
    let race_pool = pg_race_pool(&app_name).await;
    let accept_task = tokio::spawn(async move {
        tenant_repo::accept_invitation_token(&race_pool, &tok_secret, tok_entity).await
    });

    assert!(
        wait_for_application_lock(&pool, &app_name).await,
        "accept_invitation_token did not block on t0 lock"
    );

    let locked_t1: Uuid = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        crate::common::db::query_scalar(
            "SELECT id FROM tenants WHERE id = $1 FOR UPDATE",
            r#"SELECT id FROM tenants WHERE id = $1"#,
        )
        .locked()
        .bind(t1)
        .fetch_one(&mut holder_tx),
    )
    .await
    .expect("t1 lock must not block behind accept_invitation_token waiting on t0")
    .expect("lock t1");
    assert_eq!(locked_t1, t1);

    let locked_inv: Uuid = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        crate::common::db::query_scalar(
            "SELECT id FROM tenant_invitations WHERE id = $1 FOR UPDATE",
            r#"SELECT id FROM tenant_invitations WHERE id = $1"#,
        )
        .locked()
        .bind(tok_inv_id)
        .fetch_one(&mut holder_tx),
    )
    .await
    .expect("tenant_invitations lock must not block behind accept_invitation_token waiting on t0")
    .expect("lock invitation");
    assert_eq!(locked_inv, tok_inv_id);

    holder_tx.commit().await.expect("commit holder tx");
    let accepted_tenant = tokio::time::timeout(std::time::Duration::from_secs(5), accept_task)
        .await
        .expect("accept_invitation_token finishes after t0 release")
        .expect("task join")
        .expect("accept_invitation_token succeeds");
    assert_eq!(accepted_tenant, t1);

    // 2. `accept_invitation` on t1 for entity owned by t0 (t0 < t1) must lock t0 before t1.
    let dir_entity =
        make_tenant_entity(&pool, &format!("w2b-xt-pg-du-{}", Uuid::new_v4()), t0).await;
    let dir_inv = invite_with_role(
        &pool,
        t1,
        inviter,
        Some(dir_entity),
        None,
        Some(role_in_t1),
        false,
    )
    .await
    .expect("create cross-tenant direct invitation");
    let dir_inv_id = dir_inv.invitation.id;

    let mut holder_tx = pool.begin().await.expect("begin dir holder tx");
    let locked_t0: Uuid = crate::common::db::query_scalar(
        "SELECT id FROM tenants WHERE id = $1 FOR UPDATE",
        r#"SELECT id FROM tenants WHERE id = $1"#,
    )
    .locked()
    .bind(t0)
    .fetch_one(&mut holder_tx)
    .await
    .expect("lock t0");
    assert_eq!(locked_t0, t0);

    let app_name = format!("atom-xt-dir-u-{}", dir_inv_id.simple());
    let race_pool = pg_race_pool(&app_name).await;
    let accept_task =
        tokio::spawn(
            async move { tenant_repo::accept_invitation(&race_pool, t1, dir_entity).await },
        );

    assert!(
        wait_for_application_lock(&pool, &app_name).await,
        "accept_invitation did not block on t0 lock"
    );

    let locked_t1: Uuid = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        crate::common::db::query_scalar(
            "SELECT id FROM tenants WHERE id = $1 FOR UPDATE",
            r#"SELECT id FROM tenants WHERE id = $1"#,
        )
        .locked()
        .bind(t1)
        .fetch_one(&mut holder_tx),
    )
    .await
    .expect("t1 lock must not block behind accept_invitation waiting on t0")
    .expect("lock t1");
    assert_eq!(locked_t1, t1);

    let locked_inv: Uuid = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        crate::common::db::query_scalar(
            "SELECT id FROM tenant_invitations WHERE id = $1 FOR UPDATE",
            r#"SELECT id FROM tenant_invitations WHERE id = $1"#,
        )
        .locked()
        .bind(dir_inv_id)
        .fetch_one(&mut holder_tx),
    )
    .await
    .expect("tenant_invitations lock must not block behind accept_invitation waiting on t0")
    .expect("lock invitation");
    assert_eq!(locked_inv, dir_inv_id);

    holder_tx.commit().await.expect("commit dir holder tx");
    tokio::time::timeout(std::time::Duration::from_secs(5), accept_task)
        .await
        .expect("accept_invitation finishes after t0 release")
        .expect("task join")
        .expect("accept_invitation succeeds");

    // 3. `accept_invitation_token` on t1 with cross-tenant role_id in t0 (t0 < t1) locks t0 before t1.
    let role_tok_entity = make_entity(&pool, &format!("w2b-xt-pg-rtu-{}", Uuid::new_v4())).await;
    let role_tok_email = format!("w2b-xt-pg-r-{}@example.test", Uuid::new_v4());
    add_verified_email(&pool, role_tok_entity, &role_tok_email).await;
    let role_tok_inv = invite_with_role(
        &pool,
        t1,
        inviter,
        None,
        Some(&role_tok_email),
        Some(role_in_t0),
        false,
    )
    .await
    .expect("create cross-tenant role token invitation");
    let role_tok_inv_id = role_tok_inv.invitation.id;
    let role_tok_secret = role_tok_inv.token.expect("token");

    let mut holder_tx = pool.begin().await.expect("begin role tok holder tx");
    crate::common::db::query_scalar::<Uuid>(
        "SELECT id FROM tenants WHERE id = $1 FOR UPDATE",
        r#"SELECT id FROM tenants WHERE id = $1"#,
    )
    .locked()
    .bind(t0)
    .fetch_one(&mut holder_tx)
    .await
    .expect("lock t0");

    let app_name = format!("atom-xt-tok-r-{}", role_tok_inv_id.simple());
    let race_pool = pg_race_pool(&app_name).await;
    let accept_task = tokio::spawn(async move {
        tenant_repo::accept_invitation_token(&race_pool, &role_tok_secret, role_tok_entity).await
    });

    assert!(
        wait_for_application_lock(&pool, &app_name).await,
        "accept_invitation_token with cross-tenant role did not block on t0 lock"
    );

    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        crate::common::db::query_scalar::<Uuid>(
            "SELECT id FROM tenants WHERE id = $1 FOR UPDATE",
            r#"SELECT id FROM tenants WHERE id = $1"#,
        )
        .locked()
        .bind(t1)
        .fetch_one(&mut holder_tx),
    )
    .await
    .expect("t1 lock must not block behind cross-tenant role token accept")
    .expect("lock t1");

    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        crate::common::db::query_scalar::<Uuid>(
            "SELECT id FROM tenant_invitations WHERE id = $1 FOR UPDATE",
            r#"SELECT id FROM tenant_invitations WHERE id = $1"#,
        )
        .locked()
        .bind(role_tok_inv_id)
        .fetch_one(&mut holder_tx),
    )
    .await
    .expect("invitation lock must not block behind cross-tenant role token accept")
    .expect("lock invitation");

    holder_tx.commit().await.expect("commit role tok holder tx");
    let res = tokio::time::timeout(std::time::Duration::from_secs(5), accept_task)
        .await
        .expect("cross-tenant role token accept finishes")
        .expect("task join");
    assert_bad_request(res, "role assignment tenantId must match role tenantId");

    // 4. `accept_invitation` on t1 with cross-tenant role_id in t0 (t0 < t1) locks t0 before t1.
    let role_dir_entity = make_entity(&pool, &format!("w2b-xt-pg-rdu-{}", Uuid::new_v4())).await;
    let role_dir_inv = invite_with_role(
        &pool,
        t1,
        inviter,
        Some(role_dir_entity),
        None,
        Some(role_in_t0),
        false,
    )
    .await
    .expect("create cross-tenant role direct invitation");
    let role_dir_inv_id = role_dir_inv.invitation.id;

    let mut holder_tx = pool.begin().await.expect("begin role dir holder tx");
    crate::common::db::query_scalar::<Uuid>(
        "SELECT id FROM tenants WHERE id = $1 FOR UPDATE",
        r#"SELECT id FROM tenants WHERE id = $1"#,
    )
    .locked()
    .bind(t0)
    .fetch_one(&mut holder_tx)
    .await
    .expect("lock t0");

    let app_name = format!("atom-xt-dir-r-{}", role_dir_inv_id.simple());
    let race_pool = pg_race_pool(&app_name).await;
    let accept_task = tokio::spawn(async move {
        tenant_repo::accept_invitation(&race_pool, t1, role_dir_entity).await
    });

    assert!(
        wait_for_application_lock(&pool, &app_name).await,
        "accept_invitation with cross-tenant role did not block on t0 lock"
    );

    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        crate::common::db::query_scalar::<Uuid>(
            "SELECT id FROM tenants WHERE id = $1 FOR UPDATE",
            r#"SELECT id FROM tenants WHERE id = $1"#,
        )
        .locked()
        .bind(t1)
        .fetch_one(&mut holder_tx),
    )
    .await
    .expect("t1 lock must not block behind cross-tenant role direct accept")
    .expect("lock t1");

    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        crate::common::db::query_scalar::<Uuid>(
            "SELECT id FROM tenant_invitations WHERE id = $1 FOR UPDATE",
            r#"SELECT id FROM tenant_invitations WHERE id = $1"#,
        )
        .locked()
        .bind(role_dir_inv_id)
        .fetch_one(&mut holder_tx),
    )
    .await
    .expect("invitation lock must not block behind cross-tenant role direct accept")
    .expect("lock invitation");

    holder_tx.commit().await.expect("commit role dir holder tx");
    let res = tokio::time::timeout(std::time::Duration::from_secs(5), accept_task)
        .await
        .expect("cross-tenant role direct accept finishes")
        .expect("task join");
    assert_bad_request(res, "role assignment tenantId must match role tenantId");
}

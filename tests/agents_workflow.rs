//! Bounded digest jobs and the one-use SMTP action ledger.
//! Run with PostgreSQL or ATOM_TEST_BACKEND=sqlite. SMTP stays on loopback.

mod common;

use std::{sync::Arc, time::Duration};

use atom::{
    agents::{
        contract::{Citation, Definition, Input, Preview, Run, Scope, Submit, Work},
        workflow,
    },
    auth::AuthContext,
    authz::repo as authz_repo,
    config::{Config, SmtpConfig, SmtpTls},
    error::AppError,
    files::{self, NewUpload},
    identity::repo as identity_repo,
    keys,
    models::{
        entity::CreateEntity,
        enums::{Effect, EntityKind, SubjectKind},
        policy::{CreateDirectPolicy, CreatePermissionBlock},
        tenant::CreateTenant,
    },
    state::AppState,
    storage::{memory::MemoryBlobStore, once, StorageResolver},
    tenants::repo as tenant_repo,
};
use chrono::Utc;
use common::db::{query_scalar, query_shared};
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::timeout,
};
use uuid::Uuid;

struct Fixture {
    state: AppState,
    scope: Scope,
    credential: Uuid,
    input: Input,
    address: String,
}

impl Fixture {
    async fn new() -> Self {
        let db = common::pool().await;
        let credential = Uuid::new_v4();
        let mut config = Config::for_tests();
        config.agents.enabled = true;
        config.agents.model = "deterministic".into();
        config.agents.credential_id = Some(credential);
        config.storage.backend = Some("memory".into());
        config.storage.allowed_types = vec!["text/plain".into()];
        keys::bootstrap_if_needed(&db, &config.signing_keys)
            .await
            .unwrap();
        let active_keys = keys::load_active_keys(&db, &config.signing_keys)
            .await
            .unwrap();
        let state = AppState::new(db.clone(), config, active_keys, None).with_storage(
            StorageResolver::new(Arc::new(MemoryBlobStore::default()), None),
        );

        let tenant_id = tenant_repo::create_tenant(
            &db,
            CreateTenant {
                id: None,
                name: format!("digest-tenant-{}", Uuid::new_v4()),
                alias: None,
                tags: vec![],
                attributes: json!({}),
            },
            None,
        )
        .await
        .unwrap()
        .id;
        let owner_id = identity_repo::create_entity(
            &db,
            CreateEntity {
                id: None,
                kind: Some(EntityKind::Human),
                profile_id: None,
                profile_version_id: None,
                name: format!("digest-owner-{}", Uuid::new_v4()),
                alias: None,
                external_id: None,
                tenant_id: Some(tenant_id),
                attributes: json!({}),
            },
        )
        .await
        .unwrap()
        .id;
        tenant_repo::add_tenant_member(&db, tenant_id, owner_id, None)
            .await
            .unwrap();
        let address = format!("digest-{owner_id}@example.test");
        query_shared(
            "INSERT INTO entity_emails (id,entity_id,email,verified_at) VALUES ($1,$2,$3,now())",
        )
        .bind(Uuid::new_v4())
        .bind(owner_id)
        .bind(&address)
        .execute(&db)
        .await
        .unwrap();

        let read = query_scalar::<Uuid>(
            "SELECT id FROM actions WHERE name='read'",
            "SELECT id FROM actions WHERE name='read'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let mut source_ids = Vec::new();
        let documents = [
            (
                "Private deadlines",
                "Grant deadlines and notes. Submit the grant form by 15 January.\n".repeat(100),
            ),
            (
                "River measurements",
                "River depth measurements across the basin.".into(),
            ),
        ];
        for (name, text) in documents {
            let (resource, _) = files::upload(
                &state,
                &AuthContext {
                    entity_id: common::admin_id(),
                    ..Default::default()
                },
                NewUpload {
                    tenant_id: Some(tenant_id),
                    owner_id: Some(owner_id),
                    name: Some(name.into()),
                    alias: None,
                    public: false,
                },
                Some("text/plain"),
                once(text),
            )
            .await
            .unwrap();
            let block = authz_repo::create_permission_block(
                &db,
                CreatePermissionBlock {
                    tenant_id: Some(tenant_id),
                    scope_mode: "object".into(),
                    object_kind: Some("resource".into()),
                    object_type: None,
                    object_id: Some(resource.id),
                    group_id: None,
                    effect: Effect::Allow,
                    conditions: json!({}),
                    action_ids: vec![read],
                },
            )
            .await
            .unwrap();
            authz_repo::create_direct_policy(
                &db,
                CreateDirectPolicy {
                    tenant_id: Some(tenant_id),
                    subject_kind: SubjectKind::Entity,
                    subject_id: owner_id,
                    permission_block_id: block.id,
                },
            )
            .await
            .unwrap();
            source_ids.push(resource.id);
        }
        Self {
            state,
            scope: Scope {
                tenant_id,
                owner_id,
            },
            credential,
            address,
            input: Input {
                purpose: "Find deadlines in the selected notes.".into(),
                source_ids,
                preference: "Put deadlines first.".into(),
                timezone: "America/New_York".into(),
                daily_at: Some("09:00".into()),
                expected_version: None,
                paused: false,
            },
        }
    }

    async fn run(&self, definition: &Definition, id: Uuid) -> Run {
        workflow::history(&self.state, &self.scope, definition.id)
            .await
            .unwrap()
            .into_iter()
            .find(|run| run.id == id)
            .unwrap()
    }

    async fn submit(&self, work: Work) {
        workflow::submit(&self.state, self.credential, submission(work))
            .await
            .unwrap();
    }

    async fn draft(&self, definition: &Definition) -> (Uuid, Preview) {
        let run = workflow::start(&self.state, &self.scope, definition.id, "manual")
            .await
            .unwrap();
        let work = workflow::claim(&self.state, self.credential)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(work.run_id, run.id);
        self.submit(work).await;
        let preview = self.run(definition, run.id).await.preview.unwrap();
        (run.id, preview)
    }

    async fn approve(&self, run_id: Uuid, preview: &Preview) {
        workflow::decide(&self.state, &self.scope, run_id, "approve", &preview.digest)
            .await
            .unwrap();
    }
}

fn submission(work: Work) -> Submit {
    let part = &work.chunks[0];
    assert!(part.text.contains("15 January"));
    Submit {
        run_id: work.run_id,
        fence: work.fence,
        answer: "Submit the grant form by 15 January.".into(),
        citations: vec![Citation {
            source_id: part.source_id,
            revision: part.revision,
            start: part.start,
            end: part.end,
        }],
        input_tokens: 100,
        output_tokens: 12,
    }
}

async fn receive(listener: &TcpListener, acknowledge: bool) -> (String, String) {
    let (stream, _) = listener.accept().await.unwrap();
    let mut stream = BufReader::new(stream);
    let mut recipient = String::new();
    let mut body = String::new();
    let mut data = false;
    stream
        .get_mut()
        .write_all(b"220 sink ESMTP\r\n")
        .await
        .unwrap();
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await.unwrap() == 0 {
            break;
        }
        let response: &[u8] = if data && line == ".\r\n" {
            data = false;
            if !acknowledge {
                break;
            }
            b"250 accepted\r\n"
        } else if data {
            body.push_str(&line);
            continue;
        } else if line.starts_with("DATA") {
            data = true;
            b"354 send data\r\n"
        } else if line.starts_with("RCPT TO:") {
            recipient = line;
            b"250 recipient ok\r\n"
        } else if line.starts_with("QUIT") {
            stream
                .get_mut()
                .write_all(b"221 closing\r\n")
                .await
                .unwrap();
            break;
        } else {
            b"250 ok\r\n"
        };
        stream.get_mut().write_all(response).await.unwrap();
    }
    (recipient, body)
}

#[tokio::test]
#[ignore = "needs an isolated database and loopback SMTP listener"]
async fn durable_claims_consent_and_smtp_recovery() {
    let mut fixture = Fixture::new().await;
    let definition = workflow::save(&fixture.state, &fixture.scope, None, fixture.input.clone())
        .await
        .unwrap();
    let db = fixture.state.db.clone();
    query_shared("UPDATE agent_definitions SET next_due=$2 WHERE id=$1")
        .bind(definition.id)
        .bind(Utc::now().timestamp() - 172_800)
        .execute(&db)
        .await
        .unwrap();

    let (first, second) = tokio::join!(
        workflow::sweep(&fixture.state),
        workflow::sweep(&fixture.state)
    );
    first.unwrap();
    second.unwrap();
    let history = workflow::history(&fixture.state, &fixture.scope, definition.id)
        .await
        .unwrap();
    assert_eq!(
        history.len(),
        1,
        "missed daily occurrences coalesce into one"
    );

    let (first, second) = tokio::join!(
        workflow::claim(&fixture.state, fixture.credential),
        workflow::claim(&fixture.state, fixture.credential),
    );
    let claims: Vec<_> = [first.unwrap(), second.unwrap()]
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(claims.len(), 1);
    let old = claims.into_iter().next().unwrap();
    assert_eq!(old.preference, fixture.input.preference);
    query_shared("UPDATE agent_runs SET lease_until=0 WHERE id=$1")
        .bind(old.run_id)
        .execute(&db)
        .await
        .unwrap();
    assert!(matches!(
        workflow::submit(&fixture.state, fixture.credential, submission(old.clone())).await,
        Err(AppError::Conflict(_))
    ));
    workflow::sweep(&fixture.state).await.unwrap();
    query_shared("UPDATE agent_runs SET due_at=0 WHERE id=$1")
        .bind(old.run_id)
        .execute(&db)
        .await
        .unwrap();
    // Even after expiry and requeue, verification cannot obtain a second lease.
    assert!(
        workflow::claim_first(&fixture.state, fixture.credential, old.run_id)
            .await
            .unwrap()
            .is_none()
    );
    let current = workflow::claim(&fixture.state, fixture.credential)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.run_id, old.run_id);
    assert!(current.fence > old.fence);
    assert!(
        workflow::submit(&fixture.state, fixture.credential, submission(old.clone()))
            .await
            .is_err()
    );
    fixture.submit(current).await;
    let preview = fixture.run(&definition, old.run_id).await.preview.unwrap();
    assert_eq!(preview.recipient, fixture.address);
    assert!(workflow::decide(
        &fixture.state,
        &fixture.scope,
        old.run_id,
        "approve",
        &"0".repeat(64)
    )
    .await
    .is_err());
    fixture.approve(old.run_id, &preview).await;
    assert!(workflow::decide(
        &fixture.state,
        &fixture.scope,
        old.run_id,
        "approve",
        &preview.digest
    )
    .await
    .is_err());
    workflow::sweep(&fixture.state).await.unwrap();
    assert_eq!(
        fixture.run(&definition, old.run_id).await.status,
        "approved"
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    fixture.state.config.agents.dispatch = true;
    fixture.state.config.smtp = Some(SmtpConfig {
        host: "127.0.0.1".into(),
        port: listener.local_addr().unwrap().port(),
        username: None,
        password: None,
        from: "digest@example.test".into(),
        tls: SmtpTls::None,
    });
    let (first, second, message) = timeout(Duration::from_secs(5), async {
        tokio::join!(
            workflow::sweep(&fixture.state),
            workflow::sweep(&fixture.state),
            receive(&listener, true)
        )
    })
    .await
    .unwrap();
    first.unwrap();
    second.unwrap();
    assert!(message.0.contains(&preview.recipient));
    assert!(message.1.contains(&preview.subject));
    assert!(message.1.contains(&preview.body));
    assert_eq!(
        fixture.run(&definition, old.run_id).await.status,
        "accepted"
    );
    assert!(timeout(Duration::from_millis(100), listener.accept())
        .await
        .is_err());

    let (removed_member, preview) = fixture.draft(&definition).await;
    fixture.approve(removed_member, &preview).await;
    query_shared(
        "UPDATE tenant_memberships SET status='suspended' WHERE tenant_id=$1 AND entity_id=$2",
    )
    .bind(fixture.scope.tenant_id)
    .bind(fixture.scope.owner_id)
    .execute(&db)
    .await
    .unwrap();
    workflow::sweep(&fixture.state).await.unwrap();
    assert!(matches!(
        workflow::history(&fixture.state, &fixture.scope, definition.id).await,
        Err(AppError::Forbidden)
    ));
    assert!(timeout(Duration::from_millis(100), listener.accept())
        .await
        .is_err());
    tenant_repo::add_tenant_member(&db, fixture.scope.tenant_id, fixture.scope.owner_id, None)
        .await
        .unwrap();
    let invalidated = fixture.run(&definition, removed_member).await;
    assert_eq!(invalidated.status, "cancelled");
    assert!(invalidated.answer.is_none() && invalidated.preview.is_none());

    let frozen = workflow::start(&fixture.state, &fixture.scope, definition.id, "freeze-test")
        .await
        .unwrap();
    query_shared("UPDATE tenants SET status='frozen' WHERE id=$1")
        .bind(fixture.scope.tenant_id)
        .execute(&db)
        .await
        .unwrap();
    assert!(workflow::claim(&fixture.state, fixture.credential)
        .await
        .unwrap()
        .is_none());
    query_shared("UPDATE tenants SET status='active' WHERE id=$1")
        .bind(fixture.scope.tenant_id)
        .execute(&db)
        .await
        .unwrap();
    let frozen = fixture.run(&definition, frozen.id).await;
    assert_eq!(frozen.status, "cancelled");
    assert!(frozen.answer.is_none() && frozen.citations.is_empty());

    let (unacknowledged_id, preview) = fixture.draft(&definition).await;
    fixture.approve(unacknowledged_id, &preview).await;
    let (sweep, message) = timeout(Duration::from_secs(5), async {
        tokio::join!(workflow::sweep(&fixture.state), receive(&listener, false))
    })
    .await
    .unwrap();
    sweep.unwrap();
    assert!(message.1.contains(&preview.body));
    assert_eq!(
        fixture.run(&definition, unacknowledged_id).await.status,
        "outcome_unknown"
    );

    let (interrupted_id, preview) = fixture.draft(&definition).await;
    fixture.approve(interrupted_id, &preview).await;
    query_shared("UPDATE agent_actions SET status='dispatching',updated_at=0 WHERE run_id=$1")
        .bind(interrupted_id)
        .execute(&db)
        .await
        .unwrap();
    query_shared("UPDATE agent_runs SET status='dispatching' WHERE id=$1")
        .bind(interrupted_id)
        .execute(&db)
        .await
        .unwrap();
    workflow::sweep(&fixture.state).await.unwrap();
    assert_eq!(
        fixture.run(&definition, interrupted_id).await.status,
        "outcome_unknown"
    );

    let (expired_id, preview) = fixture.draft(&definition).await;
    query_shared("UPDATE agent_actions SET expires_at=0 WHERE run_id=$1")
        .bind(expired_id)
        .execute(&db)
        .await
        .unwrap();
    workflow::sweep(&fixture.state).await.unwrap();
    assert_eq!(fixture.run(&definition, expired_id).await.status, "expired");
    assert!(workflow::decide(
        &fixture.state,
        &fixture.scope,
        expired_id,
        "approve",
        &preview.digest
    )
    .await
    .is_err());
    assert!(timeout(Duration::from_millis(100), listener.accept())
        .await
        .is_err());

    let updated = workflow::save(
        &fixture.state,
        &fixture.scope,
        Some(definition.id),
        Input {
            preference: "Group related deadlines.".into(),
            expected_version: Some(definition.version),
            ..fixture.input.clone()
        },
    )
    .await
    .unwrap();
    let historical = fixture.run(&definition, old.run_id).await;
    assert_eq!(historical.status, "accepted");
    assert!(
        historical.answer.is_none()
            && historical.preview.is_none()
            && historical.citations.is_empty()
    );

    let (changed_recipient, preview) = fixture.draft(&updated).await;
    fixture.approve(changed_recipient, &preview).await;
    query_shared("UPDATE entity_emails SET verified_at=NULL WHERE entity_id=$1")
        .bind(fixture.scope.owner_id)
        .execute(&db)
        .await
        .unwrap();
    workflow::sweep(&fixture.state).await.unwrap();
    let changed = fixture.run(&updated, changed_recipient).await;
    assert_eq!(changed.status, "failed");
    assert_eq!(changed.error.as_deref(), Some("recipient_changed"));
    assert!(timeout(Duration::from_millis(100), listener.accept())
        .await
        .is_err());

    let without_mail = workflow::start(&fixture.state, &fixture.scope, updated.id, "no-mail")
        .await
        .unwrap();
    let work = workflow::claim(&fixture.state, fixture.credential)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(work.run_id, without_mail.id);
    assert_eq!(work.preference, "Group related deadlines.");
    let omitted_file = fixture.input.source_ids[1];
    assert!(work
        .chunks
        .iter()
        .all(|chunk| chunk.source_id != omitted_file));
    fixture.submit(work).await;
    let report = fixture.run(&updated, without_mail.id).await;
    assert_eq!(report.status, "completed");
    assert!(report.answer.is_some() && report.preview.is_none());

    query_shared("UPDATE resources SET revision=revision+1 WHERE id=$1")
        .bind(omitted_file)
        .execute(&db)
        .await
        .unwrap();
    let stale = fixture.run(&updated, without_mail.id).await;
    assert_eq!(stale.status, "completed");
    assert!(stale.answer.is_none() && stale.citations.is_empty());

    query_shared("UPDATE entity_emails SET verified_at=now() WHERE entity_id=$1")
        .bind(fixture.scope.owner_id)
        .execute(&db)
        .await
        .unwrap();
    let (purged_run, preview) = fixture.draft(&updated).await;
    fixture.approve(purged_run, &preview).await;
    query_shared("UPDATE agent_actions SET status='dispatching' WHERE run_id=$1")
        .bind(purged_run)
        .execute(&db)
        .await
        .unwrap();
    query_shared("UPDATE agent_runs SET status='dispatching' WHERE id=$1")
        .bind(purged_run)
        .execute(&db)
        .await
        .unwrap();
    query_shared("DELETE FROM tenants WHERE id=$1")
        .bind(fixture.scope.tenant_id)
        .execute(&db)
        .await
        .unwrap();

    let status = query_scalar::<String>(
        "SELECT status FROM agent_actions WHERE run_id=$1",
        "SELECT status FROM agent_actions WHERE run_id=$1",
    )
    .bind(purged_run)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(status, "outcome_unknown");
    let data = query_scalar::<String>(
        "SELECT data FROM agent_actions WHERE run_id=$1",
        "SELECT data FROM agent_actions WHERE run_id=$1",
    )
    .bind(purged_run)
    .fetch_one(&db)
    .await
    .unwrap();
    let data: serde_json::Value = serde_json::from_str(&data).unwrap();
    assert!(data.get("preview").is_none());
    assert_eq!(data["digest"], preview.digest);
    assert_eq!(data["approved_by"], fixture.scope.owner_id.to_string());
    assert!(data["approved_at"].as_i64().is_some());
}

/// Block the actual checkpoint update after context retrieval. The file
/// changes during this wait, so the lease holder must receive no text.
#[tokio::test]
#[ignore = "transaction interleaving requires a fresh PostgreSQL database"]
async fn claim_revalidates_after_waiting_for_the_checkpoint() {
    if std::env::var("ATOM_TEST_BACKEND").as_deref() == Ok("sqlite") {
        // SQLite serializes writes instead of allowing this interleaving.
        return;
    }
    let fixture = Fixture::new().await;
    let atom::db::Database::Postgres(pool) = &fixture.state.db else {
        return;
    };
    let definition = workflow::save(&fixture.state, &fixture.scope, None, fixture.input.clone())
        .await
        .unwrap();
    let run = workflow::start(&fixture.state, &fixture.scope, definition.id, "wait")
        .await
        .unwrap();
    sqlx::raw_sql(
        "CREATE FUNCTION stall_digest_checkpoint() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN PERFORM pg_advisory_xact_lock(791234); RETURN NEW; END $$;
         CREATE TRIGGER stall_digest_checkpoint BEFORE UPDATE ON agent_runs
         FOR EACH ROW WHEN (OLD.status='running' AND NEW.status='running')
         EXECUTE FUNCTION stall_digest_checkpoint()",
    )
    .execute(pool)
    .await
    .unwrap();
    let mut barrier = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(791234)")
        .execute(&mut *barrier)
        .await
        .unwrap();
    let change = async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_locks WHERE locktype='advisory'
                 AND database=(SELECT oid FROM pg_database WHERE datname=current_database())
                 AND objid=791234 AND NOT granted)",
            )
            .fetch_one(&mut *barrier)
            .await
            .unwrap();
            if waiting {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        sqlx::query("UPDATE resources SET revision=revision+1 WHERE id=$1")
            .bind(fixture.input.source_ids[0])
            .execute(&mut *barrier)
            .await
            .unwrap();
        barrier.commit().await.unwrap();
    };
    let (result, ()) = timeout(Duration::from_secs(20), async {
        tokio::join!(workflow::claim(&fixture.state, fixture.credential), change)
    })
    .await
    .unwrap();
    sqlx::raw_sql("DROP TRIGGER stall_digest_checkpoint ON agent_runs; DROP FUNCTION stall_digest_checkpoint()")
        .execute(pool).await.unwrap();
    assert!(result.unwrap().is_none());
    assert_eq!(fixture.run(&definition, run.id).await.status, "cancelled");

    // On history, delay the action read after loading the run data. A
    // revision change must redact the answer as well as the email preview.
    let (draft, _) = fixture.draft(&definition).await;
    let mut barrier = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE agent_actions IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *barrier)
        .await
        .unwrap();
    let change = async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_locks WHERE locktype='relation'
                 AND database=(SELECT oid FROM pg_database WHERE datname=current_database())
                 AND relation='agent_actions'::regclass AND NOT granted)",
            )
            .fetch_one(&mut *barrier)
            .await
            .unwrap();
            if waiting {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        sqlx::query("UPDATE resources SET revision=revision+1 WHERE id=$1")
            .bind(fixture.input.source_ids[0])
            .execute(&mut *barrier)
            .await
            .unwrap();
        barrier.commit().await.unwrap();
    };
    let (hidden, ()) = timeout(Duration::from_secs(20), async {
        tokio::join!(fixture.run(&definition, draft), change)
    })
    .await
    .unwrap();
    assert_eq!(hidden.status, "cancelled");
    assert_eq!(hidden.error.as_deref(), Some("delegation_revoked"));
    assert!(hidden.answer.is_none() && hidden.preview.is_none() && hidden.citations.is_empty());
}

#[tokio::test]
#[ignore = "needs an isolated database"]
async fn verification_never_claims_a_different_run() {
    let f = Fixture::new().await;
    let definition = workflow::save(&f.state, &f.scope, None, f.input.clone())
        .await
        .unwrap();
    let first = workflow::start(&f.state, &f.scope, definition.id, "first")
        .await
        .unwrap();
    let target = workflow::start(&f.state, &f.scope, definition.id, "target")
        .await
        .unwrap();
    assert!(
        workflow::claim_first(&f.state, f.credential, Uuid::new_v4())
            .await
            .unwrap()
            .is_none()
    );
    let (left, right) = tokio::join!(
        workflow::claim_first(&f.state, f.credential, target.id),
        workflow::claim_first(&f.state, f.credential, target.id),
    );
    let leases: Vec<_> = [left.unwrap(), right.unwrap()]
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(leases.len(), 1);
    assert_eq!(leases[0].run_id, target.id);
    assert_eq!(leases[0].fence, 1);
    workflow::decide(&f.state, &f.scope, target.id, "cancel", "")
        .await
        .unwrap();
    assert!(workflow::claim_first(&f.state, f.credential, target.id)
        .await
        .unwrap()
        .is_none());
    let untouched = f.run(&definition, first.id).await;
    assert_eq!(untouched.status, "queued");
    assert_eq!(untouched.attempts, 0);
    workflow::decide(&f.state, &f.scope, first.id, "cancel", "")
        .await
        .unwrap();
}

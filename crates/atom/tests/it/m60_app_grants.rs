//! Access an admin gives at runtime, through Atom's default app: grants of
//! its `@grant` templates on a device or the whole tenant, custom roles that
//! bundle them, expiry and revocation. Who manages access to a record is
//! the app's `manage_access` action, not whoever may update it. On PostgreSQL
//! and SQLite.

use atom::{
    config::Config,
    identity::service::create_access_token,
    models::token::{AccessTokenScope, CreateAccessToken},
};
use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::common::{app::World, db::query};

fn to(who: Uuid) -> Value {
    json!({ "type": "human", "id": who })
}

fn on(model: &str, id: Uuid) -> Value {
    json!({ "type": model, "id": id })
}

#[tokio::test]
#[ignore]
async fn admins_grant_access_at_runtime() {
    let db = crate::common::pool().await;
    let w = World::start(db.clone()).await;

    let acme = w.tenant("Acme").await;
    let other = w.tenant("Other").await;
    let (ada, ada_t) = w.person("ada").await;
    let (bob, bob_t) = w.person("bob").await;
    let (carol, carol_t) = w.person("carol").await;
    let (linus, linus_t) = w.person("linus").await;
    w.join(acme, ada, "admin").await;
    w.join(acme, bob, "member").await;
    w.join(acme, carol, "member").await;
    w.join(other, linus, "admin").await;
    let d1 = w.device(acme, "press-1").await;
    let d2 = w.device(acme, "press-2").await;
    let d3 = w.device(other, "lathe-1").await;
    let viewer = |who: Uuid, resource: Value| json!({ "tenant_id": acme, "template": "device_viewer", "principal": to(who), "resource": resource });

    for path in ["/app/check", "/app/explain"] {
        let (status, answer) = w
            .send(
                Method::POST,
                path,
                &bob_t,
                Some(json!({"model":"Human","id":bob,"action":"read"})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["allowed"], true);
    }
    let mut foreign = viewer(bob, on("Device", d1));
    foreign["principal"] = on("device", d3);
    assert_eq!(w.grant(&ada_t, foreign).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        w.grant(&ada_t, viewer(linus, on("Device", d1))).await.0,
        StatusCode::BAD_REQUEST
    );

    // Devices are for admins: a member sees none.
    assert_eq!(w.devices(&ada_t, acme).await, ["press-1", "press-2"]);
    let (status, body) = w
        .send(
            Method::POST,
            "/app/list",
            &ada_t,
            Some(json!({ "model": "Device", "tenant_id": acme, "limit": 1, "total": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        (
            body["items"].as_array().unwrap().len(),
            body["total"].as_i64()
        ),
        (1, Some(2)),
        "a page of one, of two"
    );
    assert!(w.devices(&bob_t, acme).await.is_empty());

    // Only whoever manages access to a device grants on it: not Bob, not another
    // tenant's admin, not on another tenant's device.
    let (status, _) = w.grant(&bob_t, viewer(bob, on("Device", d1))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a member grants himself");
    let (status, _) = w.grant(&linus_t, viewer(linus, on("Device", d1))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an admin of another tenant");
    let (status, _) = w.grant(&ada_t, viewer(bob, on("Device", d3))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a device of another tenant");

    // What a grant must name.
    let (status, body) = w
        .grant(&ada_t, json!({ "tenant_id": acme, "template": "device_admin", "principal": to(bob), "resource": on("Device", d1) }))
        .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an unknown template: {body}"
    );
    let (status, _) = w
        .grant(&ada_t, json!({ "tenant_id": acme, "template": "device_viewer", "role_id": Uuid::new_v4(), "principal": to(bob), "resource": on("Device", d1) }))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a template and a role");
    let (status, _) = w.grant(&ada_t, viewer(bob, on("Human", bob))).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "grants do not point at people here"
    );
    let (status, _) = w
        .grant(&ada_t, viewer(Uuid::new_v4(), on("Device", d1)))
        .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "a caller that does not exist"
    );

    // Bob sees what he is granted, and not an expired grant.
    let (status, body) = w.grant(&ada_t, viewer(bob, on("Device", d1))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let bob_d1: Uuid = body["id"].as_str().unwrap().parse().unwrap();
    let mut expired = viewer(bob, on("Device", d2));
    expired["expires_at"] = json!(1_000);
    assert_eq!(w.grant(&ada_t, expired).await.0, StatusCode::CREATED);
    assert_eq!(w.devices(&bob_t, acme).await, ["press-1"]);
    let list = json!({ "model": "Device", "tenant_id": other });
    let (status, body) = w.send(Method::POST, "/app/list", &bob_t, Some(list)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "not a member there: {body}");

    // A grant on the tenant covers every device in it.
    assert_eq!(
        w.grant(&ada_t, viewer(carol, on("Tenant", acme))).await.0,
        StatusCode::CREATED
    );
    assert_eq!(w.devices(&carol_t, acme).await, ["press-1", "press-2"]);

    // Who sees the grants on a device: whoever manages access to it.
    let path = format!("/app/grants?tenant_id={acme}&resource_type=Device&resource_id={d1}");
    let (status, body) = w.send(Method::GET, &path, &ada_t, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        w.send(Method::GET, &path, &bob_t, None).await.0,
        StatusCode::FORBIDDEN
    );

    // Custom roles are made by whoever manages access to the tenant: Ada, not Bob.
    let ops = json!({ "tenant_id": acme, "name": "ops", "templates": ["device_operator"] });
    let (status, _) = w
        .send(Method::POST, "/app/roles", &bob_t, Some(ops.clone()))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = w
        .send(Method::POST, "/app/roles", &ada_t, Some(ops.clone()))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let role = body["id"].as_str().unwrap().to_string();
    let (status, _) = w.send(Method::POST, "/app/roles", &ada_t, Some(ops)).await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "one role of a name per tenant"
    );
    let (status, _) = w
        .send(
            Method::POST,
            "/app/roles",
            &ada_t,
            Some(json!({ "tenant_id": acme, "name": "x", "templates": ["nope"] })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Ops on press-2 lets Bob see and operate it, but not share it, or keep it
    // past its expiry by a grant to himself.
    let (status, body) = w
        .grant(&ada_t, json!({ "tenant_id": acme, "role_id": role, "principal": to(bob), "resource": on("Device", d2) }))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(w.devices(&bob_t, acme).await, ["press-1", "press-2"]);
    let mut keep = viewer(bob, on("Device", d2));
    keep["template"] = json!("device_operator");
    for grant in [viewer(carol, on("Device", d2)), keep] {
        assert_eq!(w.grant(&bob_t, grant).await.0, StatusCode::FORBIDDEN);
    }

    // Revoking: not by Bob (he does not manage access to press-1), then by Ada.
    let revoke = format!("/app/grants/{bob_d1}?tenant_id={acme}");
    assert_eq!(
        w.send(Method::DELETE, &revoke, &bob_t, None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        w.send(Method::DELETE, &revoke, &ada_t, None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        w.send(Method::DELETE, &revoke, &ada_t, None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(w.devices(&bob_t, acme).await, ["press-2"]);

    // Removing the role takes its grants.
    let path = format!("/app/roles/{role}?tenant_id={acme}");
    assert_eq!(
        w.send(Method::DELETE, &path, &ada_t, None).await.0,
        StatusCode::NO_CONTENT
    );
    assert!(w.devices(&bob_t, acme).await.is_empty());

    // Every change, and every refusal, is in the audit log.
    let audited: Vec<(String, String)> = crate::common::db::query_as(
        "SELECT event, outcome FROM audit_logs WHERE tenant_id = $1 AND event LIKE 'app.%' ORDER BY created_at",
        "SELECT event, outcome FROM audit_logs WHERE tenant_id = $1 AND event LIKE 'app.%' ORDER BY created_at",
    )
    .bind(acme)
    .fetch_all(&db)
    .await
    .unwrap();
    for (event, outcome) in [
        ("app.grant", "allow"),
        ("app.grant", "deny"),
        ("app.revoke", "allow"),
        ("app.revoke", "deny"),
        ("app.role.create", "allow"),
        ("app.role.create", "deny"),
        ("app.role.delete", "allow"),
    ] {
        assert!(
            audited.iter().any(|(e, o)| e == event && o == outcome),
            "{event} {outcome} in {audited:?}"
        );
    }

    // Checks and writes go through the same rules. Ada (admin) renames a
    // device; Carol (member, viewer of the tenant) may not, until she is
    // made an operator of it.
    let rename = |name: &str| json!({ "tenant_id": acme, "model": "Device", "id": d1, "values": { "name": name } });
    assert_eq!(
        w.send(
            Method::POST,
            "/app/update",
            &ada_t,
            Some(rename("press-one"))
        )
        .await
        .0,
        StatusCode::OK
    );
    // A write through the app's plans counts in the caller's revision, as
    // one through Atom's own API does.
    let revision: i64 = crate::common::db::query_scalar(
        "SELECT revision FROM entities WHERE id = $1",
        "SELECT revision FROM entities WHERE id = $1",
    )
    .bind(d1)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(revision, 2);
    assert_eq!(
        w.send(Method::POST, "/app/update", &carol_t, Some(rename("mine")))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let may = |token: String, action: &'static str| {
        let w = &w;
        async move {
            let (status, body) = w
                .send(
                    Method::POST,
                    "/app/check",
                    &token,
                    Some(
                        json!({ "tenant_id": acme, "model": "Device", "id": d1, "action": action }),
                    ),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["allowed"].as_bool().unwrap()
        }
    };
    assert!(may(carol_t.clone(), "read").await && !may(carol_t.clone(), "update").await);
    let op = json!({ "tenant_id": acme, "template": "device_operator", "principal": to(carol), "resource": on("Device", d1) });
    assert_eq!(w.grant(&ada_t, op).await.0, StatusCode::CREATED);
    assert!(may(carol_t.clone(), "update").await);
    // Why: the guard holds, and the operator grant is the allow that does.
    let (status, why) = w
        .send(
            Method::POST,
            "/app/explain",
            &carol_t,
            Some(json!({ "tenant_id": acme, "model": "Device", "id": d1, "action": "update" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{why}");
    assert_eq!(why["allowed"], json!(true), "{why}");
    let holds: Vec<(String, String)> = why["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["holds"] == json!(true))
        .map(|s| {
            (
                s["kind"].as_str().unwrap().to_string(),
                s["rule"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert!(holds.iter().any(|(k, _)| k == "guard"), "{why}");
    assert!(
        holds
            .iter()
            .any(|(k, r)| k == "allow" && r.contains("granted")),
        "{why}"
    );
    assert_eq!(
        w.send(
            Method::POST,
            "/app/update",
            &carol_t,
            Some(rename("carols"))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(w.devices(&ada_t, acme).await, ["carols", "press-2"]);
    // No rule creates devices here, and the app's API deletes none; a bad
    // action or value says so.
    let (status, _) = w
        .send(
            Method::POST,
            "/app/create",
            &ada_t,
            Some(json!({ "tenant_id": acme, "model": "Device", "values": { "name": "x" } })),
        )
        .await;
    assert_ne!(status, StatusCode::CREATED);
    let del = json!({ "tenant_id": acme, "model": "Device", "id": d2 });
    assert_eq!(
        w.send(Method::POST, "/app/delete", &carol_t, Some(del))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let (status, _) = w
        .send(
            Method::POST,
            "/app/check",
            &ada_t,
            Some(json!({ "tenant_id": acme, "model": "Device", "id": d1, "action": "fly" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = w
        .send(
            Method::POST,
            "/app/update",
            &ada_t,
            Some(
                json!({ "tenant_id": acme, "model": "Device", "id": d1, "values": { "nope": 1 } }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Who may read or update a device: exactly those whose own check passes.
    // Only whoever manages access to it may ask; a page at a time.
    let holders = |token: &str, action: &str, extra: &str| {
        let path =
            format!("/app/holders?tenant_id={acme}&model=Device&id={d1}&action={action}{extra}");
        let token = token.to_string();
        let w = &w;
        async move { w.send(Method::GET, &path, &token, None).await }
    };
    for action in ["read", "update"] {
        let (status, body) = holders(&ada_t, action, "").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let mut got: Vec<String> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .collect();
        got.sort();
        let mut want = Vec::new();
        for (id, token) in [(ada, &ada_t), (bob, &bob_t), (carol, &carol_t)] {
            if may(token.clone(), action).await {
                want.push(id.to_string());
            }
        }
        want.sort();
        assert_eq!(got, want, "{action}");
        assert!(body["items"][0]["name"].is_string(), "{body}");
    }
    assert_eq!(holders(&bob_t, "read", "").await.0, StatusCode::FORBIDDEN);
    let (_, all) = holders(&ada_t, "read", "").await;
    let all = all["items"].as_array().unwrap().clone();
    assert!(all.len() >= 2, "{all:?}");
    let (_, first) = holders(&ada_t, "read", "&limit=1").await;
    assert_eq!(first["items"].as_array().unwrap(), &all[..1]);
    let after = first["next"].as_str().expect("next").to_string();
    let (_, rest) = holders(&ada_t, "read", &format!("&after={after}")).await;
    assert_eq!(rest["items"].as_array().unwrap(), &all[1..]);
    assert!(rest["next"].is_null());

    // A scoped token does only what its scopes name: Ada's token that reads
    // devices lists what she does, and changes nothing; a token for another
    // tenant reads nothing of Acme's.
    let token = |scopes: Vec<AccessTokenScope>| {
        let db = db.clone();
        async move {
            create_access_token(
                &db,
                &Default::default(),
                ada,
                CreateAccessToken {
                    name: format!("m60-scoped-{}", Uuid::new_v4()),
                    description: None,
                    expires_at: None,
                    scopes,
                },
                true,
            )
            .await
            .expect("scoped token")
            .token
        }
    };
    let scope = |action: &str, tenant: Option<Uuid>, record: Option<Uuid>| AccessTokenScope {
        model: "Device".into(),
        action: action.into(),
        tenant_id: tenant,
        record_id: record,
    };
    let reads = token(vec![scope("read", None, None)]).await;
    assert_eq!(w.devices(&reads, acme).await, w.devices(&ada_t, acme).await);
    assert!(may(reads.clone(), "read").await && !may(reads.clone(), "update").await);
    assert_eq!(
        w.send(Method::POST, "/app/update", &reads, Some(rename("scoped")))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        w.grant(&reads, viewer(bob, on("Device", d2))).await.0,
        StatusCode::FORBIDDEN,
        "managing access takes update"
    );
    let elsewhere = token(vec![
        scope("read", Some(other), None),
        scope("update", Some(other), None),
    ])
    .await;
    assert!(w.devices(&elsewhere, acme).await.is_empty());
    // A token for one device reads that device, and only reads it.
    let one = token(vec![scope("read", None, Some(d1))]).await;
    assert_eq!(w.devices(&one, acme).await.len(), 1);
    assert!(may(one.clone(), "read").await && !may(one.clone(), "update").await);
    let (status, body) = w
        .send(
            Method::POST,
            "/app/check",
            &one,
            Some(json!({ "tenant_id": acme, "model": "Device", "id": d2, "action": "read" })),
        )
        .await;
    assert_eq!(
        (status, body["allowed"].as_bool()),
        (StatusCode::OK, Some(false))
    );
    let (status, body) = w
        .send(
            Method::POST,
            "/app/list",
            &reads,
            Some(json!({ "model": "Device", "tenant_id": acme, "total": true })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let all = w.devices(&ada_t, acme).await.len() as i64;
    assert_eq!(body["total"].as_i64(), Some(all));
    let writes = token(vec![
        scope("read", Some(acme), None),
        scope("update", Some(acme), None),
    ])
    .await;
    assert_eq!(
        w.send(
            Method::POST,
            "/app/update",
            &writes,
            Some(rename("press-one"))
        )
        .await
        .0,
        StatusCode::OK
    );

    // No scoped token shares a record, though it may update it.
    assert_eq!(
        w.grant(&writes, viewer(bob, on("Device", d1))).await.0,
        StatusCode::FORBIDDEN
    );
    // Nobody manages access to a model the app declares no such action on.
    let nothing = format!("/app/grants?tenant_id={acme}&resource_type=Platform&resource_id={acme}");
    let (status, body) = w.send(Method::GET, &nothing, &ada_t, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // Writes of records are audited, made and refused, with who wrote what.
    let audited: Vec<(String, String)> = crate::common::db::query_as(
        "SELECT outcome, details->>'model' FROM audit_logs WHERE event = 'app.record.update' AND target_id = $1 ORDER BY outcome",
        "SELECT outcome, details->>'model' FROM audit_logs WHERE event = 'app.record.update' AND target_id = $1 ORDER BY outcome",
    )
    .bind(d1)
    .fetch_all(&db)
    .await
    .unwrap();
    assert!(
        audited.contains(&("allow".into(), "Device".into())),
        "{audited:?}"
    );
    assert!(
        audited.contains(&("deny".into(), "Device".into())),
        "{audited:?}"
    );
    let sent: i64 = crate::common::db::query_scalar(
        "SELECT count(*) FROM event_outbox WHERE event = 'app.record.update' AND payload->>'target_id' = $1",
        "SELECT count(*) FROM event_outbox WHERE event = 'app.record.update' AND payload->>'target_id' = $1",
    )
    .bind(d1.to_string())
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(sent > 0, "updates go out as events");

    // Purging the tenant takes its grants and roles with it.
    crate::common::db::query_shared("DELETE FROM tenants WHERE id = $1")
        .bind(acme)
        .execute(&db)
        .await
        .expect("purge Acme");
    let left: i64 = crate::common::db::query_scalar(
        "SELECT count(*) FROM grants WHERE tenant_id = $1",
        "SELECT count(*) FROM grants WHERE tenant_id = $1",
    )
    .bind(acme)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

/// Atom's platform administrators reach a tenant they are not members of,
/// where the app's rules name their role (`context.platform_roles`); a
/// caller who is neither a member nor holds such a role reaches nothing.
#[tokio::test]
#[ignore]
async fn platform_admins_reach_every_tenant_where_rules_name_them() {
    let db = crate::common::pool().await;
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let (ada, _) = w.person("ada").await;
    w.join(acme, ada, "admin").await;
    let press = w.device(acme, "press-1").await;
    let (_, outsider_t) = w.person("outsider").await;

    // Atom's admin holds `atom-admin`, outside any tenant, and is no member
    // of Acme.
    let admin = atom::config::ADMIN_ENTITY_ID;
    let admin_t = create_access_token(
        &db,
        &Default::default(),
        admin,
        CreateAccessToken {
            name: format!("m60-platform-{}", Uuid::new_v4()),
            description: None,
            expires_at: None,
            scopes: vec![],
        },
        false,
    )
    .await
    .expect("admin token")
    .token;

    assert_eq!(
        w.devices(&admin_t, acme).await,
        ["press-1"],
        "the platform admin lists Acme's devices"
    );
    let check = |token: &str, model: &str, id: Uuid, action: &str| {
        let token = token.to_string();
        let body = json!({ "tenant_id": acme, "model": model, "id": id, "action": action });
        let w = &w;
        async move {
            let (status, body) = w.send(Method::POST, "/app/check", &token, Some(body)).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["allowed"].as_bool().expect("allowed")
        }
    };
    assert!(check(&admin_t, "Device", press, "update").await);
    assert!(check(&admin_t, "Tenant", acme, "update").await);
    assert!(
        check(&admin_t, "Device", press, "delete").await,
        "platform admins remove callers too"
    );
    let (status, body) = w
        .send(
            Method::POST,
            "/app/explain",
            &admin_t,
            Some(json!({ "tenant_id": acme, "model": "Device", "id": press, "action": "read" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.to_string().contains("platform role atom-admin"),
        "the explanation says how it passed: {body}"
    );

    let list = json!({ "model": "Device", "tenant_id": acme });
    let (status, body) = w
        .send(Method::POST, "/app/list", &outsider_t, Some(list))
        .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "an outsider lists nothing: {body}"
    );
}

/// An agent is a caller of its own: created through GraphQL, signed in with
/// its own access token, a member of a tenant, and decided on by the app's
/// rules like any caller.
#[tokio::test]
#[ignore]
async fn an_agent_is_a_caller_of_its_own() {
    let db = crate::common::pool().await;
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    w.join(acme, ada, "admin").await;
    let press = w.device(acme, "press-1").await;
    let token = |who: Uuid| {
        let db = db.clone();
        async move {
            create_access_token(
                &db,
                &Default::default(),
                who,
                CreateAccessToken {
                    name: format!("m60-agent-{}", Uuid::new_v4()),
                    description: None,
                    expires_at: None,
                    scopes: vec![],
                },
                false,
            )
            .await
            .expect("token")
            .token
        }
    };

    // Atom's admin creates the agent in Acme.
    let admin_t = token(atom::config::ADMIN_ENTITY_ID).await;
    let name = format!("planner-{}", Uuid::new_v4());
    let mutation = format!(
        r#"mutation {{ createEntity(input: {{ name: "{name}", kind: agent, tenantId: "{acme}" }}) {{ id kind }} }}"#
    );
    let (status, body) = w
        .send(
            Method::POST,
            "/graphql",
            &admin_t,
            Some(json!({ "query": mutation })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["createEntity"]["kind"], "agent", "{body}");
    let agent: Uuid = body["data"]["createEntity"]["id"]
        .as_str()
        .and_then(|id| id.parse().ok())
        .expect("agent id");
    query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'agent', $2, ARRAY['member'])",
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'agent', $2, json_array('member'))",
    )
    .bind(acme)
    .bind(agent)
    .execute(&db)
    .await
    .expect("agent joins");

    // The agent signs in with its own token and asks as itself.
    let agent_t = token(agent).await;
    let check = |token: String, model: &'static str, id: Uuid, action: &'static str| {
        let w = &w;
        async move {
            let body = json!({ "tenant_id": acme, "model": model, "id": id, "action": action });
            let (status, body) = w.send(Method::POST, "/app/check", &token, Some(body)).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["allowed"].as_bool().expect("allowed")
        }
    };
    assert!(
        check(agent_t.clone(), "Agent", agent, "read").await,
        "an agent sees itself"
    );
    assert!(
        !check(agent_t.clone(), "Device", press, "read").await,
        "devices are for admins"
    );
    assert!(
        !check(agent_t.clone(), "Agent", agent, "update").await,
        "nor does it manage itself"
    );
    assert!(
        check(ada_t.clone(), "Agent", agent, "update").await,
        "its tenant's admins manage it"
    );
    assert!(check(ada_t, "Agent", agent, "manage_credentials").await);
}

/// The app's write API does no more to Atom's callers and tenants than Atom's
/// own: no move to another tenant, no lifecycle, no delete, nothing on what
/// the bootstrap configuration manages.
#[tokio::test]
#[ignore]
async fn writes_do_not_go_around_atoms_own_api() {
    let db = crate::common::pool().await;
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let other = w.tenant("Other").await;
    let (ada, ada_t) = w.person("ada").await;
    let (bob, bob_t) = w.person("bob").await;
    w.join(acme, ada, "admin").await;
    w.join(acme, bob, "member").await;
    let d = w.device(acme, "press").await;
    let operator = json!({ "tenant_id": acme, "template": "device_operator", "principal": to(bob), "resource": on("Device", d) });
    assert_eq!(w.grant(&ada_t, operator).await.0, StatusCode::CREATED);

    let write = |path: &'static str, token: &str, model: &str, id: Uuid, values: Value| {
        let mut body = json!({ "tenant_id": acme, "model": model, "id": id });
        if path != "/app/delete" {
            body["values"] = values;
        }
        let (w, token) = (&w, token.to_string());
        async move { w.send(Method::POST, path, &token, Some(body)).await.0 }
    };

    // Neither the tenant's admin nor an operator of the device moves it, or
    // writes what Atom keeps; the admin does not freeze the tenant.
    for token in [&ada_t, &bob_t] {
        for values in [
            json!({ "tenant": other }),
            json!({ "tenant": null }),
            json!({ "name": "mine", "tenant": other }),
            json!({ "status": "suspended" }),
            json!({ "managed_by": "config" }),
            json!({ "revision": 7 }),
        ] {
            let status = write("/app/update", token, "Device", d, values.clone()).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{values}");
        }
    }
    let frozen = json!({ "status": "frozen" });
    assert_eq!(
        write("/app/update", &ada_t, "Tenant", acme, frozen).await,
        StatusCode::BAD_REQUEST
    );
    let kept: (Uuid, String, String) = crate::common::db::query_as(
        "SELECT tenant_id, name, status FROM entities WHERE id = $1",
        "SELECT tenant_id, name, status FROM entities WHERE id = $1",
    )
    .bind(d)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(kept, (acme, "press".into(), "active".into()));
    // Naming the tenant it is in changes nothing, and is fine.
    let same = json!({ "name": "press-1", "tenant": acme });
    assert_eq!(
        write("/app/update", &ada_t, "Device", d, same).await,
        StatusCode::OK
    );

    // Deleting a caller or a tenant is Atom's, even for a platform admin: a
    // mark on the row would leave the credentials active, and a restore would
    // bring them back.
    crate::common::make_platform_admin(&db, ada).await;
    let credential = create_access_token(
        &db,
        &w.state.config.signing_keys,
        d,
        CreateAccessToken {
            name: "device".into(),
            description: None,
            expires_at: None,
            scopes: vec![],
        },
        false,
    )
    .await
    .unwrap()
    .token;
    for (model, id) in [("Device", d), ("Human", bob), ("Tenant", acme)] {
        assert_eq!(
            write("/app/delete", &ada_t, model, id, json!({})).await,
            StatusCode::BAD_REQUEST,
            "{model}"
        );
    }
    let alive = || async {
        w.send(Method::GET, "/app/models", &credential, None)
            .await
            .0
    };
    assert_eq!(alive().await, StatusCode::OK, "the device is not deleted");
    for (mutation, then) in [("deleteEntity", "deleted"), ("restoreEntity", "restored")] {
        let query = format!(r#"mutation {{ {mutation}(id: "{d}") }}"#);
        let (_, body) = w
            .send(
                Method::POST,
                "/graphql",
                &ada_t,
                Some(json!({ "query": query })),
            )
            .await;
        assert_eq!(body["data"][mutation], json!(true), "{body}");
        assert_eq!(alive().await, StatusCode::UNAUTHORIZED, "{then}");
    }

    // What the bootstrap configuration manages is not changed.
    query(
        r#"UPDATE "device" SET managed_by = 'config' WHERE id = $1"#,
        r#"UPDATE "device" SET managed_by = 'config' WHERE id = $1"#,
    )
    .bind(d)
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(
        write("/app/update", &ada_t, "Device", d, json!({ "name": "x" })).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(w.devices(&ada_t, acme).await, ["press-1"]);
}

/// A write or a change of access and its event last together or not at all:
/// where the outbox refuses the event, the write is undone and fails. On one
/// connection, so that no write waits for a second while it holds one.
#[tokio::test]
#[ignore]
async fn a_write_whose_event_is_not_kept_is_undone() {
    let db = crate::common::pool().await;
    let db = (db
        .with_max_connections(1, &Config::for_tests().db_pool)
        .await)
        .unwrap();
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    let (bob, _) = w.person("bob").await;
    w.join(acme, ada, "admin").await;
    w.join(acme, bob, "member").await;
    let d = w.device(acme, "press").await;
    let viewer = json!({ "tenant_id": acme, "template": "device_viewer", "principal": to(bob), "resource": on("Device", d) });
    let ops =
        |name: &str| json!({ "tenant_id": acme, "name": name, "templates": ["device_operator"] });
    let rename =
        json!({ "tenant_id": acme, "model": "Device", "id": d, "values": { "name": "renamed" } });

    let (status, grant) = w.grant(&ada_t, viewer.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{grant}");
    let (status, role) = w
        .send(Method::POST, "/app/roles", &ada_t, Some(ops("ops")))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{role}");
    let mut operator = viewer;
    operator["template"] = json!("device_operator");
    let revoke = format!(
        "/app/grants/{}?tenant_id={acme}",
        grant["id"].as_str().unwrap()
    );
    let unmake = format!(
        "/app/roles/{}?tenant_id={acme}",
        role["id"].as_str().unwrap()
    );
    let writes = [
        (Method::POST, "/app/update", Some(rename)),
        (Method::POST, "/app/grants", Some(operator)),
        (Method::POST, "/app/roles", Some(ops("ops-2"))),
        (Method::DELETE, revoke.as_str(), None),
        (Method::DELETE, unmake.as_str(), None),
    ];
    // The device's name, how many grants and roles, and how many events.
    let state = || async {
        let sql = "SELECT (SELECT name FROM entities WHERE id = $2),
                (SELECT count(*) FROM grants WHERE tenant_id = $1),
                (SELECT count(*) FROM grant_roles WHERE tenant_id = $1),
                (SELECT count(*) FROM event_outbox WHERE tenant_id = $1 AND event LIKE 'app.%')";
        crate::common::db::query_as::<(String, i64, i64, i64)>(sql, sql)
            .bind(acme)
            .bind(d)
            .fetch_one(&db)
            .await
            .unwrap()
    };
    assert_eq!(state().await, ("press".into(), 1, 1, 2));

    w.refuse_events(acme).await;
    for (method, path, body) in writes.clone() {
        let (status, body) = w.send(method, path, &ada_t, body).await;
        assert!(!status.is_success(), "{path}: {status} {body}");
        assert_eq!(state().await, ("press".into(), 1, 1, 2), "{path}");
    }

    w.accept_events(acme).await;
    for (method, path, body) in writes {
        let (status, body) = w.send(method, path, &ada_t, body).await;
        assert!(status.is_success(), "{path}: {status} {body}");
    }
    assert_eq!(state().await, ("renamed".into(), 1, 1, 7));
}

/// A field Atom does not know is refused, over REST and GraphQL as over MCP:
/// ignored, a misspelled expiry would make a grant that never ends, and a
/// misspelled filter would list everything.
#[tokio::test]
#[ignore]
async fn a_misspelled_field_is_refused() {
    let db = crate::common::pool().await;
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    let (bob, _) = w.person("bob").await;
    w.join(acme, ada, "admin").await;
    w.join(acme, bob, "member").await;
    let press = w.device(acme, "press-1").await;
    let grant = || json!({ "tenant_id": acme, "template": "device_viewer", "principal": to(bob), "resource": on("Device", press) });
    let list = || json!({ "tenant_id": acme, "model": "Device" });
    let record = || json!({ "tenant_id": acme, "model": "Device", "id": press, "action": "read" });
    let by_id = json!([{ "field": "id", "op": "eq", "value": press }]);
    let with = |mut body: Value, at: &str, value: Value| {
        let (parent, key) = at.rsplit_once('/').unwrap();
        body.pointer_mut(parent).unwrap()[key] = value;
        body
    };
    let cases = [
        (
            "grants",
            "appCreateGrant",
            with(grant(), "/expiresAt", json!(1)),
        ),
        (
            "grants",
            "appCreateGrant",
            with(grant(), "/resource/kind", json!("x")),
        ),
        ("list", "appList", with(list(), "/filter", by_id.clone())),
        ("list", "appList", with(list(), "/tenantId", json!(acme))),
        (
            "list",
            "appList",
            with(
                with(list(), "/filters", by_id),
                "/filters/0/not",
                json!(true),
            ),
        ),
        (
            "list",
            "appList",
            with(
                list(),
                "/sort",
                json!({ "field": "name", "descending": true }),
            ),
        ),
        (
            "check",
            "appCheck",
            with(record(), "/tenantId", json!(acme)),
        ),
        (
            "members",
            "appMembers",
            json!({ "tenant_id": acme, "model": "Device", "id": press, "field": "x", "member": bob, "removed": true }),
        ),
    ];
    for (path, operation, body) in cases {
        let path = format!("/app/{path}");
        let (status, answer) = w
            .send(Method::POST, &path, &ada_t, Some(body.clone()))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert_eq!(answer["code"], "BAD_REQUEST", "{body}: {answer}");
        assert!(
            answer["error"].as_str().unwrap().contains("unknown field"),
            "{answer}"
        );
        let root = match operation {
            "appList" | "appCheck" => "query",
            _ => "mutation",
        };
        let document = format!("{root}($input: JSON!) {{ {operation}(input: $input) }}");
        let request = json!({ "query": document, "variables": { "input": body } });
        let (_, answer) = w
            .send(Method::POST, "/graphql", &ada_t, Some(request))
            .await;
        let error = &answer["errors"][0];
        assert_eq!(
            error["extensions"]["code"], "BAD_REQUEST",
            "{body}: {answer}"
        );
        assert!(
            error["message"].as_str().unwrap().contains("unknown field"),
            "{answer}"
        );
    }
    let path = format!("/app/grants?tenant_id={acme}&resource_type=Device&resource_id={press}");
    let (status, answer) = w.send(Method::GET, &path, &ada_t, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["items"], json!([]), "none of them made a grant");
    let (status, answer) = w
        .send(Method::GET, &format!("{path}&limit=1"), &ada_t, None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    // Spelled right, they pass.
    let (status, answer) = w
        .grant(&ada_t, with(grant(), "/expires_at", json!(4102444800i64)))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
}

/// Two agents of one tenant, each with its own credentials, over MCP alone:
/// the app's rules and an admin's grants decide what each does on the same
/// records, not that it is an agent or which tools it is shown.
#[tokio::test]
#[ignore]
async fn two_agents_hold_only_their_own_rights_over_mcp() {
    let db = crate::common::pool().await;
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let other = w.tenant("Other").await;
    let (ada, ada_t) = w.person("ada").await;
    w.join(acme, ada, "admin").await;
    crate::common::make_platform_admin(&db, ada).await;
    let press = w.device(acme, "press").await;
    let lathe = w.device(acme, "lathe").await;
    let foreign = w.device(other, "foreign").await;

    let graphql = |query: &'static str, variables: Value| {
        let (w, token) = (&w, &ada_t);
        async move {
            let body = json!({ "query": query, "variables": variables });
            let (_, answer) = w.send(Method::POST, "/graphql", token, Some(body)).await;
            assert!(answer["errors"].is_null(), "{answer}");
            answer["data"].clone()
        }
    };
    // An admin provisions each: an identity, a role, and credentials.
    let agent = |name: &'static str, role: &'static str| async move {
        let made = graphql(
            "mutation($input: CreateEntityInput!) { createEntity(input: $input) { id } }",
            json!({ "input": { "name": format!("{name}-{}", Uuid::new_v4()), "kind": "agent", "tenantId": acme } }),
        )
        .await;
        let id = made["createEntity"]["id"].as_str().unwrap().to_string();
        graphql(
            "mutation($tenant: ID!, $id: ID!, $roles: [String!]!) { addTenantMember(tenantId: $tenant, entityId: $id, roles: $roles) }",
            json!({ "tenant": acme, "id": id, "roles": [role] }),
        )
        .await;
        id
    };
    let token = |agent: String| async move {
        let scope = |action: &str| json!({ "model": "Device", "action": action });
        let made = graphql(
            "mutation($input: CreateAccessTokenInput!) { createAccessToken(input: $input) { credentialId token } }",
            json!({ "input": { "subjectId": agent, "name": "mcp", "scopes": [scope("read"), scope("update")] } }),
        )
        .await;
        let text = |key: &str| made["createAccessToken"][key].as_str().unwrap().to_string();
        (text("token"), text("credentialId"))
    };
    // The worker holds an access token, which reads and updates devices at
    // most. The planner signs in: sharing is for a session, not a token.
    let planner = agent("planner", "admin").await;
    let worker = agent("worker", "member").await;
    let (worker_t, worker_credential) = token(worker.clone()).await;
    let (narrow_t, _) = token(planner.clone()).await;
    graphql(
        "mutation($id: ID!, $password: String!) { createPassword(entityId: $id, password: $password) }",
        json!({ "id": planner, "password": World::PASSWORD }),
    )
    .await;
    let (status, planner_t) = w.sign_in(&planner, World::PASSWORD).await;
    assert_eq!(status, StatusCode::OK);
    let planner_t = planner_t.expect("session");

    // The tool's JSON answer, or the message it was refused with.
    let call = |token: &str, tool: &'static str, arguments: Value| {
        let (w, token) = (&w, token.to_string());
        async move {
            let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": arguments } });
            let (status, answer) = w.send(Method::POST, "/mcp", &token, Some(body)).await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            let text = answer["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or_else(|| panic!("{answer}"));
            match answer["result"]["isError"].as_bool().unwrap() {
                true => Err(text.to_string()),
                false => Ok(serde_json::from_str::<Value>(text).expect("JSON")),
            }
        }
    };
    let devices = |token: &str| {
        let listed = call(
            token,
            "app_list",
            json!({ "tenant_id": acme, "model": "Device", "total": true }),
        );
        async move {
            let page = listed.await.expect("list");
            let mut names: Vec<_> = page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d["name"].as_str().unwrap().to_string())
                .collect();
            names.sort();
            assert_eq!(page["total"], names.len(), "{page}");
            names
        }
    };
    let rename = |id: Uuid, name: &str| json!({ "tenant_id": acme, "model": "Device", "id": id, "values": { "name": name } });
    let share = |template: &str, id: Uuid| json!({ "tenant_id": acme, "template": template, "principal": { "type": "agent", "id": worker }, "resource": on("Device", id) });
    let forbidden = || Err("forbidden".to_string());

    // The planner is an admin of the tenant; the worker was given nothing,
    // and cannot give itself anything.
    assert_eq!(devices(&planner_t).await, ["lathe", "press"]);
    assert_eq!(devices(&worker_t).await, Vec::<String>::new());
    for token in [&worker_t, &narrow_t] {
        let own = share("device_operator", press);
        assert_eq!(call(token, "app_create_grant", own).await, forbidden());
    }

    // The planner shares one device to operate and one to look at.
    let operate = call(
        &planner_t,
        "app_create_grant",
        share("device_operator", press),
    );
    let operate = operate.await.expect("grant")["id"].clone();
    let look = share("device_viewer", lathe);
    call(&planner_t, "app_create_grant", look)
        .await
        .expect("grant");
    assert_eq!(devices(&worker_t).await, ["lathe", "press"]);

    // On the same records the worker changes one, and the planner both.
    call(&worker_t, "app_update", rename(press, "press-1"))
        .await
        .expect("an operator updates");
    let refused = call(&worker_t, "app_update", rename(lathe, "mine")).await;
    assert_eq!(refused, forbidden());
    assert_eq!(devices(&planner_t).await, ["lathe", "press-1"]);
    call(&planner_t, "app_update", rename(lathe, "lathe-1"))
        .await
        .expect("an admin updates");

    // Taken back, the share is gone at once, and only that one.
    let grant = json!({ "tenant_id": acme, "id": operate });
    let refused = call(&worker_t, "app_delete_grant", grant.clone()).await;
    assert_eq!(refused, forbidden());
    call(&planner_t, "app_delete_grant", grant)
        .await
        .expect("revoke");
    assert_eq!(devices(&worker_t).await, ["lathe-1"]);
    let refused = call(&worker_t, "app_update", rename(press, "mine")).await;
    assert_eq!(refused, forbidden());

    // Another tenant is out of reach of both: naming it, or its record.
    for token in [&planner_t, &worker_t] {
        let list = json!({ "tenant_id": other, "model": "Device" });
        assert_eq!(call(token, "app_list", list).await, forbidden());
        let change = call(token, "app_update", rename(foreign, "mine")).await;
        assert_eq!(change, forbidden());
    }

    // The audit trail names the agent that wrote, and the one refused.
    for (who, id, outcome, count) in [
        (&worker, press, "allow", 1),
        (&worker, press, "deny", 1),
        (&worker, lathe, "deny", 1),
        (&worker, lathe, "allow", 0),
        (&planner, lathe, "allow", 1),
    ] {
        let asked = json!({ "tenantId": acme, "actorEntityId": who, "targetId": id, "event": "app.record.update", "outcome": outcome });
        let logs = call(&planner_t, "list_audit_logs", asked)
            .await
            .expect("an admin reads the tenant's audit trail");
        assert_eq!(logs["total"], count, "{who} {id} {outcome}: {logs}");
    }

    // One agent's token revoked, it is no one; the other goes on.
    graphql(
        "mutation($id: ID!) { revokeAccessToken(credentialId: $id) }",
        json!({ "id": worker_credential }),
    )
    .await;
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let (status, _) = w.send(Method::POST, "/mcp", &worker_t, Some(list)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(devices(&planner_t).await, ["lathe-1", "press-1"]);
}

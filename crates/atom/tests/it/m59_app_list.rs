//! A person signs up, logs in and lists the people of a tenant through Atom's
//! Proton project (spike, branch neutron-no-core): the whole path over the
//! caller tables the project generates, on PostgreSQL and SQLite.

use atom::{
    config::{Config, SecretBytes},
    db::Database,
    keys,
    routes::create_router,
    state::AppState,
};
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

use crate::common::db::query;

async fn send(
    state: &AppState,
    path: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::post(path).header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = create_router(state.clone())
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .expect("request");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn tenant(db: &Database, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    query(
        "INSERT INTO tenants (id, name) VALUES ($1, $2)",
        "INSERT INTO tenants (id, name) VALUES ($1, $2)",
    )
    .bind(id)
    // Tenant names are unique: a run leaves its tenants behind.
    .bind(format!("{name}-{id}"))
    .execute(db)
    .await
    .expect("create tenant");
    id
}

/// A person who belongs to `tenant` (a tenant-local identity).
async fn local_human(db: &Database, tenant: Uuid, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    for (pg, lite) in [
        (
            "INSERT INTO principals (id, kind) VALUES ($1, 'human')",
            "INSERT INTO principals (id, kind) VALUES ($1, 'human')",
        ),
        (
            r#"INSERT INTO "human" (id, name, tenant_id) VALUES ($1, $2, $3)"#,
            r#"INSERT INTO "human" (id, name, tenant_id) VALUES ($1, $2, $3)"#,
        ),
    ] {
        let mut q = query(pg, lite).bind(id);
        if pg.contains("$2") {
            q = q.bind(name).bind(tenant);
        }
        q.execute(db).await.expect("create a tenant-local person");
    }
    id
}

fn names(body: &Value) -> Vec<String> {
    let mut names: Vec<String> = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|i| i["name"].as_str().unwrap_or_default().to_string())
        .collect();
    names.sort();
    names
}

#[tokio::test]
#[ignore]
async fn the_directory_role_lists_the_people_of_a_tenant() {
    let db = crate::common::pool().await;
    atom_app::atom_project()
        .expect("Atom's Proton project compiles")
        .install(&db)
        .await
        .expect("install Atom's Proton project");

    let mut config = Config::for_tests();
    config.self_registration_enabled = true;
    config.dev_allow_unverified_email_login = true;
    config.signing_keys.key_encryption_key = Some(SecretBytes::new(vec![7; 32]).unwrap());
    let active = keys::rotate(&db, &config.signing_keys)
        .await
        .expect("signing key");
    let state = AppState::new(db.clone(), config, active, None);

    let email = format!("ada-{}@example.test", Uuid::new_v4());
    let (status, signup) = send(
        &state,
        "/auth/signup",
        None,
        // A person's name is unique: tests run again leave theirs behind.
        json!({ "name": format!("Ada-{}", Uuid::new_v4()), "email": email, "password": "Signup-Pass-4821!" }),
    )
    .await;
    assert!(status.is_success(), "signup: {status} {signup}");
    let ada: Uuid = signup["entity_id"].as_str().unwrap().parse().unwrap();

    let (status, login) = send(
        &state,
        "/auth/login",
        None,
        json!({ "identifier": email, "secret": "Signup-Pass-4821!" }),
    )
    .await;
    assert!(status.is_success(), "login: {status} {login}");
    let token = login["token"].as_str().expect("token").to_string();

    let acme = tenant(&db, "Acme").await;
    let other = tenant(&db, "Other").await;
    local_human(&db, acme, "Grace").await;
    local_human(&db, other, "Linus").await;
    query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, ARRAY['member'])",
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, json_array('member'))",
    )
    .bind(acme)
    .bind(ada)
    .execute(&db)
    .await
    .expect("Ada joins Acme");

    let list = |tenant: Uuid| json!({ "model": "Human", "tenant_id": tenant });
    let (status, body) = send(&state, "/app/list", Some(&token), list(acme)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        names(&body).is_empty(),
        "a plain member looks no one up: {body}"
    );

    // The tenant's `directory` role does.
    query(
        "UPDATE tenant_memberships SET roles = ARRAY['member', 'directory'] WHERE tenant_id = $1 AND principal_id = $2",
        "UPDATE tenant_memberships SET roles = json_array('member', 'directory') WHERE tenant_id = $1 AND principal_id = $2",
    )
    .bind(acme)
    .bind(ada)
    .execute(&db)
    .await
    .expect("Ada looks people up");
    let (status, body) = send(&state, "/app/list", Some(&token), list(acme)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        names(&body),
        ["Grace"],
        "Acme's people, not another tenant's: {body}"
    );

    for (words, found) in [("GRA", vec!["Grace"]), ("linus", vec![]), ("g%e", vec![])] {
        let mut request = list(acme);
        request["search"] = words.into();
        let (status, body) = send(&state, "/app/list", Some(&token), request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(names(&body), found, "searching {words}: {body}");
    }

    let (status, body) = send(&state, "/app/list", Some(&token), list(other)).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "not a member of Other: {body}"
    );

    let (status, _) = send(&state, "/app/list", None, list(acme)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // The app's models: for anyone signed in, and no one else.
    let models = |token: Option<&str>| {
        let mut request = Request::get("/app/models");
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        create_router(state.clone()).oneshot(request.body(Body::empty()).unwrap())
    };
    let response = models(Some(&token)).await.expect("request");
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    let body: Value = serde_json::from_slice(&bytes).expect("json");
    assert_eq!(body["tenant_model"], "Tenant");
    assert!(names(&body).iter().any(|n| n == "Device"), "{body}");
    let response = models(None).await.expect("request");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // Nothing in a tenant that is not active, whatever the app's rules: Ada's
    // own sign-in is fine, it is Acme that stops.
    let read_acme = json!({ "model": "Tenant", "id": acme, "tenant_id": acme, "action": "read" });
    let (status, body) = send(&state, "/app/check", Some(&token), read_acme.clone()).await;
    assert_eq!(
        (status, &body["allowed"]),
        (StatusCode::OK, &json!(true)),
        "{body}"
    );
    query(
        "UPDATE tenants SET status = 'inactive' WHERE id = $1",
        "UPDATE tenants SET status = 'inactive' WHERE id = $1",
    )
    .bind(acme)
    .execute(&db)
    .await
    .expect("Acme is suspended");
    let (status, body) = send(&state, "/app/list", Some(&token), list(acme)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = send(&state, "/app/check", Some(&token), read_acme.clone()).await;
    assert_eq!(
        (status, &body["allowed"]),
        (StatusCode::OK, &json!(false)),
        "{body}"
    );
    // The explanation says so.
    let (status, body) = send(&state, "/app/explain", Some(&token), read_acme).await;
    assert_eq!(
        (status, &body["allowed"], &body["steps"][0]["kind"]),
        (StatusCode::OK, &json!(false), &json!("active")),
        "{body}"
    );
}

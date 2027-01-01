//! Atom's HTTP API as its callers use it.

use atom::{
    config::{Config, SecretBytes},
    db::Database,
    keys,
    routes::create_router,
    state::AppState,
};
use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

use super::db::query;

/// Atom, served over HTTP to the people and devices a test makes.
pub struct World {
    pub state: AppState,
    db: Database,
}

impl World {
    /// Atom on `db`, with sign-up open. Events are on, so writes and grants go
    /// to the outbox; nothing delivers them.
    pub async fn start(db: Database) -> Self {
        Self::start_with(db, |_| {}).await
    }

    /// As [`World::start`], with `configure` changing the configuration.
    pub async fn start_with(db: Database, configure: impl FnOnce(&mut Config)) -> Self {
        let mut config = Config::for_tests();
        config.self_registration_enabled = true;
        config.dev_allow_unverified_email_login = true;
        config.signing_keys.key_encryption_key = Some(SecretBytes::new(vec![7; 32]).unwrap());
        config.events.amqp_url = Some("amqp://test.invalid".into());
        configure(&mut config);
        let active = keys::rotate(&db, &config.signing_keys)
            .await
            .expect("signing key");
        let state = AppState::new(db.clone(), config, active, None);
        Self { state, db }
    }

    /// From now on the outbox refuses the events of `tenant`.
    pub async fn refuse_events(&self, tenant: Uuid) {
        let tag = tenant.simple();
        match &self.db {
            Database::Postgres(pool) => sqlx::raw_sql(&format!(
                "CREATE FUNCTION refuse_{tag}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'outbox refuses'; END $$;
                 CREATE TRIGGER refuse_{tag} BEFORE INSERT ON event_outbox FOR EACH ROW
                 WHEN (NEW.tenant_id = '{tenant}') EXECUTE FUNCTION refuse_{tag}();"
            ))
            .execute(pool)
            .await
            .map(drop),
            Database::Sqlite(lite) => sqlx::raw_sql(&format!(
                "CREATE TRIGGER refuse_{tag} BEFORE INSERT ON event_outbox
                 WHEN NEW.tenant_id = X'{tag}' BEGIN SELECT RAISE(ABORT, 'outbox refuses'); END;"
            ))
            .execute(&lite.pool)
            .await
            .map(drop),
        }
        .expect("refuse events");
    }

    /// Undoes [`Self::refuse_events`].
    pub async fn accept_events(&self, tenant: Uuid) {
        let tag = tenant.simple();
        query(&format!("DROP FUNCTION refuse_{tag}() CASCADE"))
            .on_sqlite(&format!("DROP TRIGGER refuse_{tag}"))
            .execute(&self.db)
            .await
            .expect("accept events");
    }

    /// `method path` with `body`, signed in with `token`; no one when it is
    /// empty.
    pub async fn send(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        self.send_for("", method, path, token, body).await
    }

    /// [`Self::send`], by a server that has the `claim` of a job.
    pub async fn send_for(
        &self,
        claim: &str,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder().method(method).uri(path);
        if !claim.is_empty() {
            request = request.header("atom-job", claim);
        }
        if !token.is_empty() {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let body = body.map_or(Body::empty(), |b| Body::from(b.to_string()));
        let response = create_router(self.state.clone())
            .oneshot(request.body(body).unwrap())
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

    /// A person who signs up and logs in; returns their id and token.
    pub async fn person(&self, name: &str) -> (Uuid, String) {
        let (id, token, _) = self.person_and_email(name).await;
        (id, token)
    }

    /// The password every person signs up with.
    pub const PASSWORD: &'static str = "Signup-Pass-4821!";

    /// A person who signs up and logs in; returns their id, token and email.
    pub async fn person_and_email(&self, name: &str) -> (Uuid, String, String) {
        let email = format!("{name}-{}@example.test", Uuid::new_v4());
        let pass = Self::PASSWORD;
        let signup = |path: &str, body: Value| {
            let state = self.state.clone();
            let path = path.to_string();
            async move {
                let response = create_router(state)
                    .oneshot(
                        Request::post(path)
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(body.to_string()))
                            .unwrap(),
                    )
                    .await
                    .expect("request");
                let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("body");
                serde_json::from_slice::<Value>(&bytes).expect("json")
            }
        };
        let s = signup(
            "/auth/signup",
            // A person's name is unique: tests run again leave theirs behind.
            json!({ "name": format!("{name}-{}", &Uuid::new_v4().to_string()[..8]), "email": email, "password": pass }),
        )
        .await;
        let id: Uuid = s["entity_id"].as_str().expect("entity_id").parse().unwrap();
        let l = signup(
            "/auth/login",
            json!({ "identifier": email, "secret": pass }),
        )
        .await;
        (id, l["token"].as_str().expect("token").to_string(), email)
    }

    /// Sign in as `identifier` with `secret`: the answer, and the token on
    /// success.
    pub async fn sign_in(&self, identifier: &str, secret: &str) -> (StatusCode, Option<String>) {
        let body = json!({ "identifier": identifier, "secret": secret });
        let response = create_router(self.state.clone())
            .oneshot(
                Request::post("/auth/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .expect("request");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let answer: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let token = answer["token"].as_str().map(str::to_string);
        (status, token)
    }

    pub async fn tenant(&self, name: &str) -> Uuid {
        let id = Uuid::new_v4();
        query("INSERT INTO tenants (id, name) VALUES ($1, $2)")
            .bind(id)
            // Tenant names are unique: a run leaves its tenants behind.
            .bind(format!("{name}-{id}"))
            .execute(&self.db)
            .await
            .expect("tenant");
        id
    }

    pub async fn join(&self, tenant: Uuid, who: Uuid, role: &str) {
        query("INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, ARRAY[$3])").on_sqlite("INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, json_array($3))")
        .bind(tenant)
        .bind(who)
        .bind(role)
        .execute(&self.db)
        .await
        .expect("join");
    }

    pub async fn device(&self, tenant: Uuid, name: &str) -> Uuid {
        let id = Uuid::new_v4();
        query("INSERT INTO principals (id, kind) VALUES ($1, 'device')")
            .bind(id)
            .execute(&self.db)
            .await
            .expect("register device");
        query(r#"INSERT INTO "device" (id, name, tenant_id) VALUES ($1, $2, $3)"#)
            .bind(id)
            .bind(name)
            .bind(tenant)
            .execute(&self.db)
            .await
            .expect("device");
        id
    }

    pub async fn devices(&self, token: &str, tenant: Uuid) -> Vec<String> {
        let (status, body) = self
            .send(
                Method::POST,
                "/app/list",
                token,
                Some(json!({ "model": "Device", "tenant_id": tenant })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let mut names: Vec<String> = body["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|i| i["name"].as_str().unwrap_or_default().to_string())
            .collect();
        names.sort();
        names
    }

    /// A token of the holder of `by` for `scopes` alone.
    pub async fn token(&self, by: &str, scopes: Value) -> String {
        let body = json!({ "name": format!("t-{}", Uuid::new_v4()), "scopes": scopes });
        let made = self.send(Method::POST, "/access-tokens", by, Some(body));
        let (status, made) = made.await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["token"].as_str().expect("token").to_string()
    }

    pub async fn grant(&self, token: &str, body: Value) -> (StatusCode, Value) {
        self.send(Method::POST, "/app/grants", token, Some(body))
            .await
    }
}

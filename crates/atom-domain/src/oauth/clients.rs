//! The apps that may ask people for access: registered by who runs the
//! platform, or known by the document that describes them.

use chrono::{DateTime, Utc};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::types::Json;
use url::Url;
use uuid::Uuid;

use super::{document, OAuthError};
use crate::{
    audit::{self, AuditEvent, AuditMeta},
    auth::AuthContext,
    authz::proton::{self, Check},
    cache::{invalidate::guarded_mutation, keys, CacheCategory},
    config::Config,
    crypto,
    db::{on_pool, on_tx, Database, DbTransaction},
    error::{db_err, AppError},
    models::enums::AuditOutcome,
    operation::{audited, callout},
    state::AppState,
};

/// The most addresses one app is sent back to.
pub(crate) const MOST_REDIRECTS: usize = 20;
/// The longest name of an app, in characters.
const LONGEST_NAME: usize = 100;
const SECRET_PREFIX: &str = "atom_cs_";

/// An app as it is kept.
#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct Client {
    pub id: Uuid,
    pub client_id: String,
    pub from_document: bool,
    pub name: String,
    pub redirect_uris: Json<Vec<String>>,
    pub secret_hash: Option<Vec<u8>>,
}

/// An app, for who runs the platform.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ClientSummary {
    pub id: Uuid,
    /// What the app calls itself in its requests.
    pub client_id: String,
    pub name: String,
    #[sqlx(json)]
    pub redirect_uris: Vec<String>,
    /// It has a secret, and shows it with every code and refresh token.
    pub confidential: bool,
    /// Nobody registered it: it described itself.
    pub from_document: bool,
    /// How many people let it in.
    pub people: i64,
    pub created_at: DateTime<Utc>,
}

/// Which page of the apps to list.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListClients {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct ClientList {
    pub items: Vec<ClientSummary>,
    pub total: i64,
}

/// An app that was registered, or got a new secret. The secret is shown once.
#[derive(Debug, Serialize)]
pub struct RegisteredClient {
    pub client: ClientSummary,
    pub client_secret: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewClient {
    pub name: String,
    pub redirect_uris: Vec<String>,
    /// Whether the app has a server that can keep a secret. One that runs on
    /// the person's own device or in the browser cannot.
    #[serde(default)]
    pub confidential: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientChange {
    pub name: Option<String>,
    pub redirect_uris: Option<Vec<String>>,
}

/// An app's name as people see it: one line, and nothing invisible in it that
/// would have it read as another's.
pub(crate) fn app_name(name: &str) -> Result<String, AppError> {
    let shown: String = name
        .chars()
        .filter(|c| !is_hidden(*c))
        .take(LONGEST_NAME)
        .collect();
    let shown = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    match shown.is_empty() {
        true => Err(AppError::bad_request("the app needs a name")),
        false => Ok(shown),
    }
}

/// Control characters, but for white space, and marks that turn or hide text.
fn is_hidden(c: char) -> bool {
    (c.is_control() && !c.is_whitespace())
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// Refuses an address nobody should be sent to with a code.
pub(crate) fn check_redirect(uri: &str) -> Result<(), String> {
    let bad = |why: &str| Err(format!("redirect address {uri:?}: {why}"));
    let Ok(url) = Url::parse(uri) else {
        return bad("not a full address");
    };
    if uri.len() > 2_000 || uri.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return bad("too long, or with white space");
    }
    if url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() {
        return bad("no fragment, name or password can be in it");
    }
    match url.scheme() {
        "https" => Ok(()),
        "http" if is_loopback(&url) => Ok(()),
        "http" => bad("http only on this machine (localhost), https elsewhere"),
        // What a browser itself acts on, and is not an app.
        "javascript" | "data" | "vbscript" | "file" | "filesystem" | "blob" | "about" | "ws"
        | "wss" | "ftp" | "view-source" => bad("not the address of an app"),
        // An app on the person's own device: `com.example.app:/callback`.
        _ => Ok(()),
    }
}

fn is_loopback(url: &Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

/// Whether `uri` leads to a site, which only its owner answers for. Any
/// program on the person's machine can take the other kinds.
pub(crate) fn leads_to_site(uri: &str) -> bool {
    uri.starts_with("https://")
}

impl Client {
    /// Whether the app is sent back to `asked`: one of its addresses, letter
    /// by letter. A program on the person's own machine takes whatever port is
    /// free, so there the port does not count (RFC 8252, 7.3).
    pub fn returns_to(&self, asked: &str) -> bool {
        let without_port = |uri: &str| {
            let mut url = Url::parse(uri).ok()?;
            if url.scheme() != "http" || !is_loopback(&url) {
                return None;
            }
            url.set_port(None).ok()?;
            Some(url)
        };
        self.redirect_uris.iter().any(|known| {
            known == asked
                || matches!((without_port(known), without_port(asked)), (Some(a), Some(b)) if a == b)
        })
    }

    /// The host that answers for an app nobody registered.
    pub fn host(&self) -> Option<String> {
        let url = self.from_document.then(|| Url::parse(&self.client_id))?;
        url.ok()?.host_str().map(str::to_string)
    }

    /// Whether the app is who it says. One without a secret says it has none.
    pub fn verify(&self, config: &Config, secret: Option<&str>) -> Result<(), OAuthError> {
        let kek = config.signing_keys.key_encryption_key.as_ref();
        let proven = match (&self.secret_hash, secret) {
            (None, None) => true,
            (Some(kept), Some(secret)) => kek.is_some_and(|kek| {
                crypto::hmac_sha256_verify(kek.expose(), secret.as_bytes(), kept)
            }),
            _ => false,
        };
        // The deployment may have stopped taking apps from there since.
        let accepted = !self.from_document
            || document::address(&config.oauth_provider, &self.client_id).is_ok();
        match proven && accepted {
            true => Ok(()),
            false => Err(OAuthError::client()),
        }
    }
}

const COLUMNS: &str = "id, client_id, from_document, name, redirect_uris, secret_hash";

/// The app that is kept as `client_id`.
pub(crate) async fn find(db: &Database, client_id: &str) -> Result<Option<Client>, AppError> {
    on_pool!(db, |pool| sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM oauth_clients WHERE client_id = $1"
    ))
    .bind(client_id)
    .fetch_optional(pool)
    .await)
    .map_err(db_err)
}

/// The app `client_id` names: a registered one, or as its document describes it
/// now. The error is for the person to read; there is nobody to send it to.
pub(crate) async fn resolve(state: &AppState, client_id: &str) -> Result<Client, AppError> {
    if !document::is_address(client_id) {
        let client = find(state.pool(), client_id).await?;
        return client.ok_or_else(|| AppError::bad_request("there is no such app here"));
    }
    let said = document::read(&state.config.oauth_provider, client_id).await;
    let document::Document {
        name,
        redirect_uris,
    } = said.map_err(AppError::BadRequest)?;
    Ok(Client {
        id: Uuid::nil(),
        client_id: client_id.to_string(),
        from_document: true,
        name,
        redirect_uris: Json(redirect_uris),
        secret_hash: None,
    })
}

/// Keeps `client` when it is known by its document, and returns its row's id.
/// It is only kept once somebody lets it in.
pub(crate) async fn keep_in_tx(
    tx: &mut DbTransaction<'_>,
    client: &Client,
) -> Result<Uuid, AppError> {
    if !client.from_document {
        return Ok(client.id);
    }
    on_tx!(tx, |conn| sqlx::query_scalar(
        "INSERT INTO oauth_clients (client_id, from_document, name, redirect_uris)
         VALUES ($1, true, $2, $3)
         ON CONFLICT (client_id) DO UPDATE
         SET name = excluded.name, redirect_uris = excluded.redirect_uris, updated_at = now()
         RETURNING id",
    )
    .bind(&client.client_id)
    .bind(&client.name)
    .bind(&client.redirect_uris)
    .fetch_one(conn)
    .await)
    .map_err(db_err)
}

/// Makes sure the bootstrap file's app `client_id` is registered, without a
/// secret. One that is there already has to be as declared.
pub async fn declare_in_tx(
    tx: &mut DbTransaction<'_>,
    client_id: &str,
    name: &str,
    redirect_uris: &[String],
) -> Result<(), AppError> {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c);
    if !client_id.starts_with(|c: char| c.is_ascii_lowercase()) || !client_id.chars().all(plain) {
        return Err(AppError::bad_request(
            "client_id takes lowercase letters, digits, `-` and `_`, and begins with a letter",
        ));
    }
    let name = app_name(name)?;
    checked_redirects(redirect_uris)?;
    on_tx!(tx, |conn| sqlx::query(
        "INSERT INTO oauth_clients (client_id, name, redirect_uris)
         VALUES ($1, $2, $3) ON CONFLICT (client_id) DO NOTHING",
    )
    .bind(client_id)
    .bind(&name)
    .bind(Json(redirect_uris))
    .execute(conn)
    .await
    .map(drop))
    .map_err(db_err)?;
    let kept: Client = on_tx!(tx, |conn| sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM oauth_clients WHERE client_id = $1"
    ))
    .bind(client_id)
    .fetch_one(conn)
    .await)
    .map_err(db_err)?;
    match kept.name == name && kept.redirect_uris.0 == redirect_uris && kept.secret_hash.is_none() {
        true => Ok(()),
        false => Err(AppError::conflict(
            "the app is registered with another name or other addresses",
        )),
    }
}

// ─── Running them ────────────────────────────────────────────────────────────

async fn admit(state: &AppState, auth: &AuthContext) -> Result<(), AppError> {
    let check = Check::platform(auth, "manage_platform");
    proton::require(state.pool(), auth, check).await?;
    super::enabled(state)
}

fn meta<'a>(auth: &AuthContext, event: &'a str, id: Option<Uuid>) -> AuditMeta<'a> {
    AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "oauth_client",
        target_id: id,
        event,
    }
}

fn done<'a>(meta: &AuditMeta<'a>, id: Uuid, details: serde_json::Value) -> AuditEvent<'a> {
    AuditEvent {
        actor_entity_id: meta.actor_entity_id,
        tenant_id: None,
        target_kind: Some("oauth_client"),
        target_id: Some(id),
        event: meta.event,
        outcome: AuditOutcome::Allow,
        details,
    }
}

const SUMMARY: &str = "SELECT c.id, c.client_id, c.name, c.redirect_uris,
        c.secret_hash IS NOT NULL AS confidential, c.from_document, c.created_at,
        (SELECT count(DISTINCT g.entity_id) FROM oauth_grants g
         JOIN credentials k ON k.id = g.credential_id AND k.status = 'active'
         WHERE g.client = c.id) AS people
     FROM oauth_clients c";

async fn summary(db: &Database, id: Uuid) -> Result<ClientSummary, AppError> {
    on_pool!(db, |pool| sqlx::query_as(&format!(
        "{SUMMARY} WHERE c.id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await)
    .map_err(db_err)?
    .ok_or_else(no_client)
}

fn no_client() -> AppError {
    AppError::not_found("no such app")
}

/// Every app that is registered, or was let in by somebody.
pub async fn list(
    state: &AppState,
    auth: &AuthContext,
    page: ListClients,
) -> Result<ClientList, AppError> {
    callout(state, auth, "oauthClients", || {
        let mut args = json!({ "limit": page.limit, "offset": page.offset });
        if let Some(args) = args.as_object_mut() {
            args.retain(|_, value| !value.is_null());
        }
        args
    })
    .await?;
    admit(state, auth).await?;
    let total = on_pool!(state.pool(), |pool| sqlx::query_scalar(
        "SELECT count(*) FROM oauth_clients"
    )
    .fetch_one(pool)
    .await)
    .map_err(db_err)?;
    let items = on_pool!(state.pool(), |pool| sqlx::query_as(&format!(
        "{SUMMARY} ORDER BY c.name, c.id LIMIT $1 OFFSET $2"
    ))
    .bind(page.limit.unwrap_or(100).clamp(1, 100))
    .bind(page.offset.unwrap_or(0).max(0))
    .fetch_all(pool)
    .await)
    .map_err(db_err)?;
    Ok(ClientList { items, total })
}

fn checked_redirects(uris: &[String]) -> Result<(), AppError> {
    if uris.is_empty() || uris.len() > MOST_REDIRECTS {
        return Err(AppError::bad_request(format!(
            "an app needs 1 to {MOST_REDIRECTS} redirect addresses"
        )));
    }
    for uri in uris {
        check_redirect(uri).map_err(AppError::BadRequest)?;
    }
    Ok(())
}

/// A new secret, and the digest of it that is kept.
fn new_secret(config: &Config) -> Result<(String, Vec<u8>), AppError> {
    let kek = (config.signing_keys.key_encryption_key.as_ref()).ok_or_else(|| {
        AppError::Internal(anyhow::anyhow!(
            "an app's secret needs ATOM_KEY_ENCRYPTION_KEY"
        ))
    })?;
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let secret = format!("{SECRET_PREFIX}{}", hex::encode(bytes));
    let digest = crypto::hmac_sha256(kek.expose(), secret.as_bytes());
    Ok((secret, digest))
}

/// Register an app.
pub async fn create(
    state: &AppState,
    auth: &AuthContext,
    input: NewClient,
) -> Result<RegisteredClient, AppError> {
    let args = json!({ "input": {
        "name": input.name,
        "redirectUris": input.redirect_uris,
        "confidential": input.confidential,
    } });
    callout(state, auth, "createOauthClient", || args.clone()).await?;
    let meta = meta(auth, "oauth_client.create", None);
    let details = json!({
        "name": input.name,
        "redirect_uris": input.redirect_uris,
        "confidential": input.confidential,
    });
    let result = async {
        admit(state, auth).await?;
        let name = app_name(&input.name)?;
        checked_redirects(&input.redirect_uris)?;
        let secret = (input.confidential.then(|| new_secret(&state.config))).transpose()?;
        let (secret, digest) = secret.unzip();
        let id = Uuid::new_v4();
        let mut tx = state.begin().await.map_err(db_err)?;
        on_tx!(&mut tx, |conn| {
            sqlx::query(
            "INSERT INTO oauth_clients (id, client_id, name, redirect_uris, secret_hash, created_by)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(id.to_string())
        .bind(name)
        .bind(Json(&input.redirect_uris))
        .bind(digest)
        .bind(auth.entity_id)
        .execute(conn)
        .await
        .map(drop)
        })
        .map_err(db_err)?;
        let events = state.config.events.enabled();
        let event = done(&meta, id, details.clone());
        audit::commit_with_audit(state.pool(), tx, events, &event).await?;
        Ok(RegisteredClient {
            client: summary(state.pool(), id).await?,
            client_secret: secret,
        })
    }
    .await;
    audited(state, meta, details, result).await
}

/// The registered app `id`, locked. One that described itself is not changed
/// here: its document is.
async fn registered_in_tx(tx: &mut DbTransaction<'_>, id: Uuid) -> Result<Client, AppError> {
    let client: Client = lock_in_tx(tx, id).await?.ok_or_else(no_client)?;
    match client.from_document {
        true => Err(AppError::conflict(
            "this app describes itself: only its own document changes it",
        )),
        false => Ok(client),
    }
}

async fn lock_in_tx(tx: &mut DbTransaction<'_>, id: Uuid) -> Result<Option<Client>, AppError> {
    on_tx!(tx, |conn, locking| sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM oauth_clients WHERE id = $1 {}",
        locking("FOR UPDATE")
    ))
    .bind(id)
    .fetch_optional(conn)
    .await)
    .map_err(db_err)
}

/// Change a registered app's name or addresses.
pub async fn update(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
    change: ClientChange,
) -> Result<ClientSummary, AppError> {
    let mut input = json!({});
    if let Some(name) = &change.name {
        input["name"] = json!(name);
    }
    if let Some(uris) = &change.redirect_uris {
        input["redirectUris"] = json!(uris);
    }
    let args = || json!({ "id": id, "input": input });
    callout(state, auth, "updateOauthClient", args).await?;
    let meta = meta(auth, "oauth_client.update", Some(id));
    let details = json!({ "name": change.name, "redirect_uris": change.redirect_uris });
    let result = async {
        admit(state, auth).await?;
        let name = change.name.as_deref().map(app_name).transpose()?;
        if let Some(uris) = &change.redirect_uris {
            checked_redirects(uris)?;
        }
        let mut tx = state.begin().await.map_err(db_err)?;
        let now = registered_in_tx(&mut tx, id).await?;
        on_tx!(&mut tx, |conn| sqlx::query(
            "UPDATE oauth_clients SET name = $2, redirect_uris = $3, updated_at = now()
             WHERE id = $1",
        )
        .bind(id)
        .bind(name.unwrap_or(now.name))
        .bind(Json(change.redirect_uris.unwrap_or(now.redirect_uris.0)))
        .execute(conn)
        .await
        .map(drop))
        .map_err(db_err)?;
        let events = state.config.events.enabled();
        let event = done(&meta, id, details.clone());
        audit::commit_with_audit(state.pool(), tx, events, &event).await?;
        summary(state.pool(), id).await
    }
    .await;
    audited(state, meta, details, result).await
}

/// Give a registered app a new secret. The old one stops working at once; the
/// people who let the app in stay connected.
pub async fn rotate_secret(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
) -> Result<RegisteredClient, AppError> {
    callout(
        state,
        auth,
        "rotateOauthClientSecret",
        || json!({ "id": id }),
    )
    .await?;
    let meta = meta(auth, "oauth_client.rotate_secret", Some(id));
    let result = async {
        admit(state, auth).await?;
        let (secret, digest) = new_secret(&state.config)?;
        let mut tx = state.begin().await.map_err(db_err)?;
        if registered_in_tx(&mut tx, id).await?.secret_hash.is_none() {
            return Err(AppError::conflict(
                "this app was registered as one that cannot keep a secret",
            ));
        }
        on_tx!(&mut tx, |conn| sqlx::query(
            "UPDATE oauth_clients SET secret_hash = $2, updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .bind(digest)
        .execute(conn)
        .await
        .map(drop))
        .map_err(db_err)?;
        let events = state.config.events.enabled();
        let event = done(&meta, id, json!({}));
        audit::commit_with_audit(state.pool(), tx, events, &event).await?;
        Ok(RegisteredClient {
            client: summary(state.pool(), id).await?,
            client_secret: Some(secret),
        })
    }
    .await;
    audited(state, meta, json!({}), result).await
}

/// Remove an app. Everybody's connection to it ends at once.
pub async fn delete(state: &AppState, auth: &AuthContext, id: Uuid) -> Result<(), AppError> {
    callout(state, auth, "deleteOauthClient", || json!({ "id": id })).await?;
    let meta = meta(auth, "oauth_client.delete", Some(id));
    let result = async {
        admit(state, auth).await?;
        // Whoever is let in between the look and the lock is seen by the next
        // round; nobody is after the lock.
        for _ in 0..5 {
            let seen = connected(state.pool(), id).await?;
            let cached: Vec<String> = seen.iter().map(|id| keys::credential(*id)).collect();
            let removed = guarded_mutation(
                state.cache.as_deref(),
                CacheCategory::Credential,
                &cached,
                || remove(state, &meta, id, &seen),
            )
            .await?;
            if removed {
                return Ok(());
            }
        }
        Err(AppError::conflict(
            "people are connecting to this app right now: try again",
        ))
    }
    .await;
    audited(state, meta, json!({}), result).await
}

const CONNECTED: &str = "SELECT g.credential_id FROM oauth_grants g
     JOIN credentials k ON k.id = g.credential_id AND k.status = 'active'
     WHERE g.client = $1 ORDER BY g.credential_id";

async fn connected(db: &Database, id: Uuid) -> Result<Vec<Uuid>, AppError> {
    on_pool!(db, |pool| sqlx::query_scalar(CONNECTED)
        .bind(id)
        .fetch_all(pool)
        .await)
    .map_err(db_err)
}

/// Removes the app `id` when `seen` is all that is connected to it.
async fn remove(
    state: &AppState,
    meta: &AuditMeta<'_>,
    id: Uuid,
    seen: &[Uuid],
) -> Result<bool, AppError> {
    let mut tx = state.begin().await.map_err(db_err)?;
    let client = lock_in_tx(&mut tx, id).await?.ok_or_else(no_client)?;
    let now: Vec<Uuid> = on_tx!(&mut tx, |conn| sqlx::query_scalar(CONNECTED)
        .bind(id)
        .fetch_all(conn)
        .await)
    .map_err(db_err)?;
    if now.iter().any(|id| !seen.contains(id)) {
        return Ok(false);
    }
    for sql in [
        "UPDATE credentials SET status = 'revoked'
         WHERE id IN (SELECT credential_id FROM oauth_grants WHERE client = $1)",
        "DELETE FROM oauth_clients WHERE id = $1",
    ] {
        on_tx!(&mut tx, |conn| sqlx::query(sql)
            .bind(id)
            .execute(conn)
            .await
            .map(drop))
        .map_err(db_err)?;
    }
    let details = json!({ "name": client.name, "connections": now.len() });
    let events = state.config.events.enabled();
    audit::commit_with_audit(state.pool(), tx, events, &done(meta, id, details)).await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(uris: &[&str]) -> Client {
        Client {
            id: Uuid::new_v4(),
            client_id: "app".into(),
            from_document: false,
            name: "App".into(),
            redirect_uris: Json(uris.iter().map(|u| u.to_string()).collect()),
            secret_hash: None,
        }
    }

    #[test]
    fn an_app_is_sent_to_a_site_or_to_a_program_on_the_device() {
        for ok in [
            "https://app.example.com/callback?x=1",
            "http://localhost:4000/callback",
            "http://127.0.0.1/callback",
            "http://[::1]:1/",
            "com.example.app:/callback",
            "cursor://anysphere.cursor/callback",
        ] {
            assert!(check_redirect(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "/callback",
            "http://app.example.com/callback",
            "http://localhost.example.com/callback",
            "https://app.example.com/callback#x",
            "https://user:pass@app.example.com/",
            "https://app.example.com/a b",
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,x",
            "file:///etc/passwd",
        ] {
            assert!(check_redirect(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_a_port_on_the_persons_own_machine_may_differ() {
        let site = client(&["https://app.example.com/callback"]);
        assert!(site.returns_to("https://app.example.com/callback"));
        for bad in [
            "https://app.example.com/callback/",
            "https://app.example.com/callback?x=1",
            "https://app.example.com:8443/callback",
            "https://evil.example.com/callback",
            "http://app.example.com/callback",
        ] {
            assert!(!site.returns_to(bad), "{bad}");
        }
        let program = client(&["http://localhost/callback"]);
        assert!(program.returns_to("http://localhost:53211/callback"));
        for bad in [
            "http://localhost:53211/other",
            "http://127.0.0.1:53211/callback",
            "https://localhost:53211/callback",
            "http://localhost.evil.example.com/callback",
        ] {
            assert!(!program.returns_to(bad), "{bad}");
        }
    }

    #[test]
    fn a_name_is_one_line_with_nothing_hidden() {
        assert_eq!(app_name("  My\n app\u{200b} ").unwrap(), "My app");
        assert_eq!(app_name(&"x".repeat(500)).unwrap().len(), LONGEST_NAME);
        assert!(app_name(" \u{202e} ").is_err());
    }
}

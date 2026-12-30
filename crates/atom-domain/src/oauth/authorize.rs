//! An app asks, and the person answers: `/oauth/authorize` and the consent
//! page behind it.
//!
//! What is wrong with a request goes back to the app, but for its name and
//! where to send people: while those do not hold there is nobody to tell but
//! the person.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use url::Url;
use uuid::Uuid;

use super::{
    clients::{self, leads_to_site, Client},
    issuer, person, scopes,
    tokens::{self, NewCode},
    OAuthError, Params,
};
use crate::{
    audit::{self, AuditEvent, AuditMeta},
    auth::AuthContext,
    config::Config,
    crypto,
    db::{on_pool, on_tx, DbTransaction},
    error::{db_err, AppError},
    identity::{access_tokens, repo},
    models::{enums::AuditOutcome, tenant::ListTenants},
    operation::audited,
    state::AppState,
    tenants::repo as tenants,
};

/// The most tenants the consent page offers to choose from.
const MOST_TENANTS: i64 = 100;

/// What becomes of a request.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Answer {
    /// Nothing to ask: the person goes on to this address.
    Go { redirect_to: String },
    /// The person is to be asked this.
    Ask(Box<Question>),
}

/// What the consent page shows.
#[derive(Debug, Serialize)]
pub struct Question {
    pub app: String,
    /// The host that answers for the app, when nobody registered it.
    pub host: Option<String>,
    /// Where the person goes on to: a host, or the scheme of an app on their
    /// own device.
    pub returns_to: String,
    pub scopes: Vec<String>,
    /// The scopes that come with the rest and cannot be taken out.
    pub fixed: Vec<String>,
    pub name: String,
    pub email: Option<String>,
    /// The tenants the app can be held to one of.
    pub tenants: Vec<Choice>,
    /// The app wants the person to sign in again first.
    pub sign_in_again: bool,
}

#[derive(Debug, Serialize)]
pub struct Choice {
    pub id: Uuid,
    pub name: String,
}

/// What the person said on the consent page.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    /// The request itself, as the app sent it.
    pub query: String,
    pub allow: bool,
    /// What the person left of the scopes; all of them when not said.
    pub scopes: Option<Vec<String>>,
    /// The one tenant the app is held to.
    pub tenant_id: Option<Uuid>,
}

/// Why a request goes no further.
enum Stop {
    /// Said to the person, here.
    Here(AppError),
    /// Said to the app, by sending the person back with it.
    Back(String),
}

impl From<AppError> for Stop {
    fn from(error: AppError) -> Self {
        Self::Here(error)
    }
}

impl Stop {
    fn answer(self) -> Result<Answer, AppError> {
        match self {
            Self::Here(error) => Err(error),
            Self::Back(redirect_to) => Ok(Answer::Go { redirect_to }),
        }
    }
}

/// A request that holds together.
struct Wanted {
    client: Client,
    back: Back,
    scopes: Vec<String>,
    code_challenge: Option<String>,
    nonce: Option<String>,
    prompt: Vec<String>,
    max_age: Option<i64>,
    /// When Atom first sent the person to the consent page with this.
    asked_at: Option<i64>,
}

/// The way back to the app.
struct Back {
    uri: String,
    state: Option<String>,
}

impl Back {
    fn with(&self, config: &Config, said: &[(&str, &str)]) -> Result<String, AppError> {
        let mut url = Url::parse(&self.uri).map_err(|e| AppError::Internal(e.into()))?;
        {
            let mut query = url.query_pairs_mut();
            for (name, value) in said {
                query.append_pair(name, value);
            }
            if let Some(state) = &self.state {
                query.append_pair("state", state);
            }
            query.append_pair("iss", issuer(config));
        }
        Ok(url.into())
    }

    fn error(&self, config: &Config, error: &OAuthError) -> Stop {
        let said = [
            ("error", error.code),
            ("error_description", error.description.as_str()),
        ];
        match self.with(config, &said) {
            Ok(url) => Stop::Back(url),
            Err(error) => Stop::Here(error),
        }
    }
}

/// Reads the request in `query`. `fetch` says whether an app's document may be
/// fetched for it, which only a signed-in person's request does.
async fn read(state: &AppState, query: &str, fetch: bool) -> Result<Wanted, Stop> {
    let here = |error: OAuthError| Stop::Here(AppError::bad_request(error.description));
    let params = Params::read(query).map_err(here)?;
    let client_id = params.need("client_id").map_err(here)?;
    let client = match fetch {
        true => clients::resolve(state, client_id).await?,
        false => clients::find(state.pool(), client_id)
            .await?
            .ok_or_else(|| AppError::bad_request("there is no such app here"))?,
    };
    let uri = params.need("redirect_uri").map_err(here)?;
    if !client.returns_to(uri) {
        return Err(Stop::Here(AppError::bad_request(
            "the app asked to send you to an address that is not known as its own",
        )));
    }
    let back = Back {
        uri: uri.to_string(),
        state: params.get("state").map(str::to_string),
    };
    match terms(&state.config, &client, &params) {
        Ok((scopes, prompt, max_age)) => Ok(Wanted {
            client,
            back,
            scopes,
            code_challenge: params.get("code_challenge").map(str::to_string),
            nonce: params.get("nonce").map(str::to_string),
            prompt,
            max_age,
            asked_at: asked_at(&state.config, &params),
        }),
        Err(error) => Err(back.error(&state.config, &error)),
    }
}

/// How long after signing in for a request somebody has to answer it.
const ANSWER_SECS: i64 = 600;

/// The request `query` with `asked_at`: that Atom sends the person to the
/// consent page with it now. It is signed with the whole request, as it goes
/// through the person's browser.
pub fn asked_now(config: &Config, query: &str) -> Result<String, AppError> {
    // What cannot be read is no request; the page says so.
    let Ok(params) = Params::read(query) else {
        return Ok(query.to_string());
    };
    let kek = (config.signing_keys.key_encryption_key.as_ref())
        .ok_or_else(|| AppError::Internal(anyhow::anyhow!("no key to sign requests")))?;
    let now = Utc::now().timestamp();
    let by = crypto::hmac_sha256(kek.expose(), &signed(&params, now));
    Ok(format!("{query}&asked_at={now}.{}", hex::encode(by)))
}

/// What `asked_at` says, when Atom wrote it for just this request.
fn asked_at(config: &Config, params: &Params) -> Option<i64> {
    let (at, by) = params.get("asked_at")?.split_once('.')?;
    let (at, by) = (at.parse().ok()?, hex::decode(by).ok()?);
    let kek = config.signing_keys.key_encryption_key.as_ref()?;
    crypto::hmac_sha256_verify(kek.expose(), &signed(params, at), &by).then_some(at)
}

fn signed(params: &Params, at: i64) -> Vec<u8> {
    let rest = params.without("asked_at");
    format!("atom oauth asked {at} {rest}").into_bytes()
}

/// Whether somebody signed in at `at` because of a request from `asked`, and
/// not so long ago that it may be somebody else by now.
fn signed_in_for(asked: i64, at: i64, now: i64) -> bool {
    at >= asked && now - at <= ANSWER_SECS
}

/// What the app asks for: the scopes, `prompt` and `max_age`.
type Terms = (Vec<String>, Vec<String>, Option<i64>);

fn terms(config: &Config, client: &Client, params: &Params) -> Result<Terms, OAuthError> {
    if params.get("request").is_some() {
        return Err(OAuthError::new("request_not_supported", "no request here"));
    }
    if params.get("request_uri").is_some() {
        return Err(OAuthError::new(
            "request_uri_not_supported",
            "no request_uri here",
        ));
    }
    if params.need("response_type")? != "code" {
        return Err(OAuthError::new(
            "unsupported_response_type",
            "response_type must be code",
        ));
    }
    if params.get("response_mode").is_some_and(|m| m != "query") {
        return Err(OAuthError::request("response_mode must be query"));
    }
    params.check_resources(config)?;
    let asked =
        scopes::parse(params.get("scope")).map_err(|why| OAuthError::new("invalid_scope", why))?;
    match params.get("code_challenge") {
        Some(challenge) => {
            if params.get("code_challenge_method") != Some("S256") {
                return Err(OAuthError::request("code_challenge_method must be S256"));
            }
            let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
            if challenge.len() != 43 || !challenge.bytes().all(plain) {
                return Err(OAuthError::request("code_challenge is not one of S256"));
            }
        }
        None => {
            // An OpenID Connect app with a secret and a nonce is as safe from
            // a code of somebody else's, and older ones know no PKCE.
            let nonce = asked.iter().any(|s| s == scopes::OPENID) && params.get("nonce").is_some();
            if client.secret_hash.is_none() || !nonce {
                return Err(OAuthError::request("code_challenge is missing (PKCE)"));
            }
        }
    }
    let prompt: Vec<String> = (params.get("prompt").unwrap_or_default().split_whitespace())
        .map(str::to_string)
        .collect();
    let known = ["none", "login", "consent", "select_account"];
    if prompt.iter().any(|p| !known.contains(&p.as_str()))
        || (prompt.len() > 1 && prompt.iter().any(|p| p == "none"))
    {
        return Err(OAuthError::request("prompt is not one Atom knows"));
    }
    let max_age = (params.get("max_age").map(str::parse::<u32>).transpose())
        .map_err(|_| OAuthError::request("max_age is not a number of seconds"))?;
    Ok((asked, prompt, max_age.map(i64::from)))
}

impl Wanted {
    fn prompts(&self, what: &str) -> bool {
        self.prompt.iter().any(|p| p == what)
    }

    /// Whether somebody who signed in at `signed_in` has to do so again.
    fn sign_in_again(&self, signed_in: DateTime<Utc>) -> bool {
        let (at, now) = (signed_in.timestamp(), Utc::now().timestamp());
        let did = (self.asked_at).is_some_and(|asked| signed_in_for(asked, at, now));
        !did && (self.prompts("login") || self.max_age.is_some_and(|most| now - at > most))
    }
}

/// The person at the browser, and when they signed in. An app they let in, a
/// token of theirs and who reads as them cannot let another app in.
async fn in_person(state: &AppState, auth: &AuthContext) -> Result<DateTime<Utc>, AppError> {
    let session = auth.require_session()?;
    if auth.viewer.is_some() {
        return Err(AppError::Forbidden);
    }
    Ok(repo::get_session(state.pool(), session).await?.created_at)
}

/// What to do with the request in `query`: go on when the person said yes to
/// as much before, ask them otherwise.
pub async fn consider(
    state: &AppState,
    auth: Option<&AuthContext>,
    query: &str,
) -> Result<Answer, AppError> {
    super::enabled(state)?;
    match consider_or_stop(state, auth, query).await {
        Ok(answer) => Ok(answer),
        Err(stop) => stop.answer(),
    }
}

async fn consider_or_stop(
    state: &AppState,
    auth: Option<&AuthContext>,
    query: &str,
) -> Result<Answer, Stop> {
    let config = &state.config;
    let wanted = read(state, query, auth.is_some()).await?;
    let silent = wanted.prompts("none");
    let refuse = |code, why: &str| wanted.back.error(config, &OAuthError::new(code, why));
    let Some(auth) = auth else {
        return Err(match silent {
            true => refuse("login_required", "nobody is signed in"),
            false => AppError::unauthorized("sign in first").into(),
        });
    };
    let signed_in = in_person(state, auth).await?;
    let again = wanted.sign_in_again(signed_in);
    if again && silent {
        return Err(refuse("login_required", "the person has to sign in again"));
    }
    if !again && !wanted.prompts("consent") && !wanted.prompts("select_account") {
        if let Some((before, tenant)) = remembered(state, auth, &wanted).await? {
            let said = Said {
                scopes: wanted.scopes.clone(),
                tenant,
                before: Some(before),
            };
            if let Some(redirect_to) = agree(state, auth, &wanted, said, signed_in).await? {
                return Ok(Answer::Go { redirect_to });
            }
        }
    }
    if silent {
        return Err(refuse("consent_required", "the person has to be asked"));
    }
    Ok(Answer::Ask(Box::new(
        question(state, auth, wanted, again).await?,
    )))
}

/// The connection by which the person already let this app have just this, and
/// its tenant.
/// Only a site's owner gets what is sent to it, so any other app is asked
/// about each time: a program on the person's machine can call itself as it
/// likes.
async fn remembered(
    state: &AppState,
    auth: &AuthContext,
    wanted: &Wanted,
) -> Result<Option<(Uuid, Option<Uuid>)>, AppError> {
    if !leads_to_site(&wanted.back.uri) {
        return Ok(None);
    }
    on_pool!(state.pool(), |pool| sqlx::query_as(
        "SELECT g.credential_id, g.tenant_id FROM oauth_grants g
         JOIN oauth_clients c ON c.id = g.client
         JOIN credentials k ON k.id = g.credential_id AND k.status = 'active'
         WHERE c.client_id = $1 AND g.entity_id = $2 AND g.scope = $3
         ORDER BY g.created_at DESC LIMIT 1"
    )
    .bind(&wanted.client.client_id)
    .bind(auth.entity_id)
    .bind(wanted.scopes.join(" "))
    .fetch_optional(pool)
    .await)
    .map_err(db_err)
}

/// The scopes the person cannot take out: without them the app gets an answer
/// it did not ask for, and they give nothing by themselves.
fn is_fixed(scope: &str) -> bool {
    scope == scopes::OPENID || scope == scopes::OFFLINE
}

async fn question(
    state: &AppState,
    auth: &AuthContext,
    wanted: Wanted,
    sign_in_again: bool,
) -> Result<Question, AppError> {
    let person = repo::get_entity(state.pool(), auth.entity_id).await?;
    let email = person::email(state.pool(), auth.entity_id).await?;
    let tenants = match wanted.scopes.iter().any(|s| scopes::on_records(s)) {
        true => {
            let all = serde_json::from_value::<ListTenants>(json!({ "limit": MOST_TENANTS }))
                .map_err(|e| AppError::Internal(e.into()))?;
            tenants::list_tenants_for_entity(state.pool(), auth, all)
                .await?
                .items
        }
        false => Vec::new(),
    };
    let uri = Url::parse(&wanted.back.uri).map_err(|e| AppError::Internal(e.into()))?;
    let site = matches!(uri.scheme(), "https" | "http");
    let returns_to = match uri.host_str().filter(|_| site) {
        Some(host) => host.to_string(),
        None => format!("{}:", uri.scheme()),
    };
    Ok(Question {
        host: wanted.client.host(),
        app: wanted.client.name,
        returns_to,
        fixed: (wanted.scopes.iter().filter(|s| is_fixed(s)).cloned()).collect(),
        scopes: wanted.scopes,
        name: person.name,
        email: email.map(|(email, _)| email),
        tenants: (tenants.into_iter())
            .map(|t| Choice {
                id: t.id,
                name: t.name,
            })
            .collect(),
        sign_in_again,
    })
}

/// The person's answer. Returns where they go on to.
pub async fn decide(
    state: &AppState,
    auth: &AuthContext,
    decision: Decision,
) -> Result<String, AppError> {
    super::enabled(state)?;
    let signed_in = in_person(state, auth).await?;
    let wanted = match read(state, &decision.query, true).await {
        Ok(wanted) => wanted,
        Err(Stop::Back(redirect_to)) => return Ok(redirect_to),
        Err(Stop::Here(error)) => return Err(error),
    };
    let deny = || {
        let said = [
            ("error", "access_denied"),
            ("error_description", "the person said no"),
        ];
        wanted.back.with(&state.config, &said)
    };
    if !decision.allow {
        return deny();
    }
    if wanted.sign_in_again(signed_in) {
        return Err(AppError::conflict("sign in again first"));
    }
    let left = |scope: &String| {
        is_fixed(scope) || (decision.scopes.as_ref()).is_none_or(|left| left.contains(scope))
    };
    let scopes: Vec<String> = wanted.scopes.iter().filter(|s| left(s)).cloned().collect();
    if scopes.iter().all(|s| s == scopes::OFFLINE) {
        return deny();
    }
    if let Some(tenant) = decision.tenant_id {
        let mut tx = state.begin().await.map_err(db_err)?;
        let theirs = tenants::active_member_tenant_ids_in(&mut tx, auth.entity_id).await?;
        if !theirs.contains(&tenant) {
            return Err(AppError::bad_request("you are not a member of this tenant"));
        }
    }
    let said = Said {
        scopes,
        tenant: decision.tenant_id,
        before: None,
    };
    let redirect_to = agree(state, auth, &wanted, said, signed_in).await?;
    redirect_to.ok_or(AppError::Forbidden)
}

/// What the person lets the app have.
struct Said {
    scopes: Vec<String>,
    tenant: Option<Uuid>,
    /// They are not asked now: this connection says that they agreed before.
    before: Option<Uuid>,
}

/// Lets the app have what was said, and returns the address with its code.
/// None when it was said before, and the person has disconnected the app since.
async fn agree(
    state: &AppState,
    auth: &AuthContext,
    wanted: &Wanted,
    said: Said,
    signed_in: DateTime<Utc>,
) -> Result<Option<String>, AppError> {
    let Said {
        scopes,
        tenant,
        before,
    } = said;
    let details = json!({
        "client_id": wanted.client.client_id,
        "scope": scopes.join(" "),
        "tenant_id": tenant,
    });
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "credential",
        target_id: None,
        event: "oauth.authorize",
    };
    let result = async {
        let mut tx = state.begin().await.map_err(db_err)?;
        if (repo::lock_active_entity(&mut tx, auth.entity_id).await?).is_none() {
            return Err(AppError::Forbidden);
        }
        let credential_id = match before {
            // Only what is still there: a new one takes asking the person.
            Some(before) => {
                if !access_tokens::hold_grant_in_tx(&mut tx, auth.entity_id, before).await? {
                    return Ok(None);
                }
                before
            }
            None => grant(&mut tx, auth.entity_id, wanted, &scopes, tenant).await?,
        };
        let code = NewCode {
            credential_id,
            redirect_uri: &wanted.back.uri,
            code_challenge: wanted.code_challenge.as_deref(),
            nonce: wanted.nonce.as_deref(),
            auth_time: signed_in,
        };
        let code = tokens::new_code(&mut tx, &state.config, code).await?;
        let redirect_to = wanted.back.with(&state.config, &[("code", &code)])?;
        let event = AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: None,
            target_kind: Some("credential"),
            target_id: Some(credential_id),
            event: "oauth.authorize",
            outcome: AuditOutcome::Allow,
            details: details.clone(),
        };
        let events = state.config.events.enabled();
        audit::commit_with_audit(state.pool(), tx, events, &event).await?;
        Ok(Some(redirect_to))
    }
    .await;
    audited(state, meta, details, result).await
}

/// The credential of the grant for exactly this: the one there is, or a new
/// one. So an app that is connected twice is one line in the person's list.
async fn grant(
    tx: &mut DbTransaction<'_>,
    entity: Uuid,
    wanted: &Wanted,
    scopes: &[String],
    tenant: Option<Uuid>,
) -> Result<Uuid, AppError> {
    let client = clients::keep_in_tx(tx, &wanted.client).await?;
    let scope = scopes.join(" ");
    let there: Option<Uuid> = on_tx!(tx, |conn| sqlx::query_scalar(
        "SELECT g.credential_id FROM oauth_grants g
         JOIN credentials k ON k.id = g.credential_id AND k.status = 'active'
         WHERE g.client = $1 AND g.entity_id = $2 AND g.scope = $3
           AND g.tenant_id IS NOT DISTINCT FROM $4
         ORDER BY g.created_at LIMIT 1"
    )
    .bind(client)
    .bind(entity)
    .bind(&scope)
    .bind(tenant)
    .fetch_optional(conn)
    .await)
    .map_err(db_err)?;
    if let Some(credential) = there {
        if access_tokens::hold_grant_in_tx(tx, entity, credential).await? {
            return Ok(credential);
        }
    }
    let from = match wanted.client.host() {
        Some(host) => format!("Connected app, from {host}"),
        None => "Connected app".to_string(),
    };
    let credential =
        access_tokens::open_grant_in_tx(tx, entity, &wanted.client.name, &from).await?;
    on_tx!(tx, |conn| sqlx::query(
        "INSERT INTO oauth_grants (credential_id, client, entity_id, scope, tenant_id)
         VALUES ($1, $2, $3, $4, $5)"
    )
    .bind(credential)
    .bind(client)
    .bind(entity)
    .bind(&scope)
    .bind(tenant)
    .execute(conn)
    .await
    .map(drop))
    .map_err(
        |error| match crate::error::is_foreign_key_violation(&error) {
            true => AppError::conflict("the app was removed just now"),
            false => db_err(error),
        },
    )?;
    // What it allows is written with the first tokens.
    Ok(credential)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signing_in_for_a_request_counts_for_a_while() {
        let (asked, minute) = (1_000_000, 60);
        assert!(signed_in_for(asked, asked, asked));
        assert!(signed_in_for(
            asked,
            asked + 5 * minute,
            asked + 14 * minute
        ));
        // Before the app asked, and too long ago.
        assert!(!signed_in_for(asked, asked - 1, asked));
        assert!(!signed_in_for(asked, asked, asked + 11 * minute));
    }
}

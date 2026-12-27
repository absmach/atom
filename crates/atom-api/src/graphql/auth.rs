use async_graphql::{Context, ErrorExtensions, Object, Result, ID};

use crate::{
    auth::AuthContext,
    error::AppError,
    identity::sign_in,
    models::{
        enums::CredentialKind,
        session::{LoginRequest, SignupRequest},
    },
    rate_limit::{self, RateLimitCategory},
    state::AppState,
};

use super::types::{
    parse_id, parse_optional_id, LoginInput, LoginResponse, RefreshTokenInput, Session,
    SignupInput, SignupResponse, TokenPairResponse,
};

#[derive(Default)]
pub struct AuthQuery;

/// The caller, or nobody: the sign-in operations are open.
fn caller(ctx: &Context<'_>) -> AuthContext {
    ctx.data_opt::<AuthContext>().cloned().unwrap_or_default()
}

/// Signing in, up and on counts under the limit of `/auth/*` too, once for each
/// time a document asks for it.
fn admit(ctx: &Context<'_>, state: &AppState) -> Result<()> {
    match ctx.data_opt::<rate_limit::Client>() {
        Some(client) => {
            rate_limit::admit(state, RateLimitCategory::AuthRoutes, client).map_err(gql_error)
        }
        None => Ok(()),
    }
}

#[Object]
impl AuthQuery {
    async fn health(&self, ctx: &Context<'_>) -> Result<&'static str> {
        let state = ctx.data::<AppState>()?;
        sign_in::health(state, &caller(ctx))
            .await
            .map_err(gql_error)
    }

    async fn session(&self, ctx: &Context<'_>, id: ID) -> Result<Session> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let session = sign_in::session(state, &auth, id)
            .await
            .map_err(gql_error)?;
        Ok(session.into())
    }
}

#[derive(Default)]
pub struct AuthMutation;

#[Object]
impl AuthMutation {
    async fn login(&self, ctx: &Context<'_>, input: LoginInput) -> Result<LoginResponse> {
        let state = ctx.data::<AppState>()?;
        admit(ctx, state)?;
        let request = LoginRequest {
            kind: parse_login_credential_kind(&input.kind)?,
            identifier: input.identifier,
            secret: input.secret,
            tenant_id: parse_optional_id(input.tenant_id, "tenantId")?,
            tenant_alias: input.tenant_alias,
        };
        let response = sign_in::login(state, &caller(ctx), request)
            .await
            .map_err(gql_error)?;
        Ok(response.into())
    }

    async fn signup(&self, ctx: &Context<'_>, input: SignupInput) -> Result<SignupResponse> {
        let state = ctx.data::<AppState>()?;
        admit(ctx, state)?;
        let request = SignupRequest {
            name: input.name,
            email: input.email,
            password: input.password,
            attributes: input.attributes.0,
        };
        let response = sign_in::signup(state, &caller(ctx), request)
            .await
            .map_err(gql_error)?;
        Ok(response.into())
    }

    async fn logout(&self, ctx: &Context<'_>) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        sign_in::logout(state, &auth).await.map_err(gql_error)?;
        Ok(true)
    }

    /// Exchange a refresh token for a new access JWT + rotated refresh token.
    /// Deliberately skips `require_auth`: the client sends no Authorization
    /// header, so `graphql_handler`'s wrapper would otherwise reject an
    /// expired JWT before this resolver ever runs (see `src/graphql/mod.rs`).
    async fn refresh_token(
        &self,
        ctx: &Context<'_>,
        input: RefreshTokenInput,
    ) -> Result<TokenPairResponse> {
        let state = ctx.data::<AppState>()?;
        admit(ctx, state)?;
        let request = sign_in::Refresh {
            refresh_token: input.refresh_token,
        };
        let response = sign_in::refresh_token(state, &caller(ctx), request)
            .await
            .map_err(gql_error)?;
        Ok(response.into())
    }

    #[graphql(
        deprecation = "Use refreshToken instead. This mutation still requires a valid \
        (non-expired) access JWT and will be removed in a future breaking release."
    )]
    async fn refresh_session(&self, ctx: &Context<'_>) -> Result<LoginResponse> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let response = sign_in::refresh_session(state, &auth)
            .await
            .map_err(gql_error)?;
        Ok(response.into())
    }
}

fn parse_login_credential_kind(value: &str) -> Result<CredentialKind> {
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "password" => Ok(CredentialKind::Password),
        "shared_key" => Ok(CredentialKind::SharedKey),
        other => Err(gql_error(AppError::bad_request(format!(
            "unsupported credential kind: {other}"
        )))),
    }
}

/// The one GraphQL adapter over `AppError` (issue #101): every resolver
/// failure across the codebase goes through this, so `code`/`retryable`/
/// `retryAfterSeconds` land on every one of them without touching each of
/// the ~240 call sites individually. `requestId` is *not* set here — this
/// function has no access to it — it is stamped centrally afterward, on
/// every error in the response, by `graphql::attach_error_metadata`.
/// Derives its public shape from `AppError::public_contract`, the single
/// exhaustive mapping — do not hand-roll message/code rules here again.
pub(crate) fn gql_error(err: AppError) -> async_graphql::Error {
    let contract = err.public_contract();
    async_graphql::Error::new(contract.message).extend_with(|_, e| {
        e.set("code", contract.code.as_str());
        e.set("retryable", contract.retryable);
        if let Some(retry_after_secs) = contract.retry_after_secs {
            e.set("retryAfterSeconds", retry_after_secs);
        }
        if let Some(revision) = contract.revision {
            e.set("revision", revision);
        }
    })
}

pub(crate) fn require_auth(ctx: &Context<'_>) -> Result<AuthContext> {
    ctx.data::<AuthContext>()
        .cloned()
        .map_err(|_| gql_error(AppError::unauthorized("missing authentication")))
}

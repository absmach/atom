use async_graphql::{Context, Object, Result, ID};

use crate::{
    identity::credentials,
    models::{
        enums::CredentialStatus,
        token::{self as token_model, AccessTokenQuery, NewAccessToken},
    },
    state::AppState,
};

use super::{
    auth::{gql_error, require_auth},
    types::{
        parse_id, parse_optional_timestamp, AccessToken, AccessTokenList, AccessTokenResponse,
        AccessTokenScopeInput, CreateAccessTokenInput, CreateSharedKeyInput, Credential,
        CredentialList, SharedKeyResponse,
    },
};

#[derive(Default)]
pub struct CredentialQuery;

#[Object]
impl CredentialQuery {
    async fn credentials(&self, ctx: &Context<'_>, entity_id: ID) -> Result<CredentialList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let entity_id = parse_id(entity_id, "entityId")?;
        let list = credentials::list(state, &auth, entity_id)
            .await
            .map_err(gql_error)?;
        Ok(CredentialList {
            items: list.items.into_iter().map(Credential::from).collect(),
            total: list.total,
        })
    }

    /// The caller's own tokens by default. `subjectId` names another owner —
    /// a *delegated* listing gated exactly like delegated minting (unscoped
    /// caller with `manage` on the target or its tenant), so the admin who
    /// provisions a service token can inspect its ceiling and usage afterwards.
    /// `connected` takes only the apps the owner let in, or only other tokens.
    async fn access_tokens(
        &self,
        ctx: &Context<'_>,
        subject_id: Option<ID>,
        status: Option<String>,
        connected: Option<bool>,
        limit: Option<i32>,
        offset: Option<i32>,
    ) -> Result<AccessTokenList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let query = AccessTokenQuery {
            subject_id: subject_id.map(|id| parse_id(id, "subjectId")).transpose()?,
            status: parse_credential_status(status.as_deref())?,
            connected,
            limit: limit.map(i64::from),
            offset: offset.map(i64::from),
        };
        let list = credentials::access_tokens(state, &auth, query)
            .await
            .map_err(gql_error)?;
        Ok(AccessTokenList {
            items: list.items.into_iter().map(AccessToken::from).collect(),
            total: list.total,
        })
    }
}

#[derive(Default)]
pub struct CredentialMutation;

#[Object]
impl CredentialMutation {
    /// Change the caller's own password, given the current one. The caller's
    /// other sessions end.
    async fn change_own_password(
        &self,
        ctx: &Context<'_>,
        current_password: String,
        new_password: String,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let change = token_model::PasswordChange {
            current_password,
            new_password,
        };
        credentials::change_own_password(state, &auth, change)
            .await
            .map_err(gql_error)?;
        Ok(true)
    }

    /// Set an entity's password; the one it had stops working. A caller sets
    /// its own only when it has none, and otherwise changes it with
    /// `changeOwnPassword`.
    async fn create_password(
        &self,
        ctx: &Context<'_>,
        entity_id: ID,
        password: String,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let entity_id = parse_id(entity_id, "entityId")?;
        let input = token_model::NewPassword { password };
        credentials::create_password(state, &auth, entity_id, input)
            .await
            .map_err(gql_error)?;
        Ok(true)
    }

    async fn create_access_token(
        &self,
        ctx: &Context<'_>,
        input: CreateAccessTokenInput,
    ) -> Result<AccessTokenResponse> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let input = NewAccessToken {
            name: input.name,
            description: input.description,
            expires_at: parse_optional_timestamp(input.expires_at, "expiresAt")?,
            scopes: scopes_into_model(input.scopes)?,
            subject_id: input
                .subject_id
                .map(|id| parse_id(id, "subjectId"))
                .transpose()?,
            scoped: input.scoped.unwrap_or(true),
        };
        let token = credentials::create_access_token(state, &auth, input)
            .await
            .map_err(gql_error)?;
        Ok(token.into())
    }

    async fn replace_access_token_scopes(
        &self,
        ctx: &Context<'_>,
        credential_id: ID,
        scopes: Vec<AccessTokenScopeInput>,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let credential_id = parse_id(credential_id, "credentialId")?;
        let scopes = scopes_into_model(scopes)?;
        credentials::replace_access_token_scopes(state, &auth, credential_id, scopes)
            .await
            .map_err(gql_error)?;
        Ok(true)
    }

    async fn revoke_access_token(&self, ctx: &Context<'_>, credential_id: ID) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let credential_id = parse_id(credential_id, "credentialId")?;
        credentials::revoke_access_token(state, &auth, credential_id)
            .await
            .map_err(gql_error)?;
        Ok(true)
    }

    async fn create_shared_key(
        &self,
        ctx: &Context<'_>,
        entity_id: ID,
        input: CreateSharedKeyInput,
    ) -> Result<SharedKeyResponse> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let entity_id = parse_id(entity_id, "entityId")?;
        let input = token_model::CreateSharedKey {
            expires_at: parse_optional_timestamp(input.expires_at, "expiresAt")?,
            description: input.description,
            key: input.key,
        };
        let key = credentials::create_shared_key(state, &auth, entity_id, input)
            .await
            .map_err(gql_error)?;
        Ok(key.into())
    }

    async fn reveal_shared_key(
        &self,
        ctx: &Context<'_>,
        entity_id: ID,
        credential_id: ID,
    ) -> Result<SharedKeyResponse> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let entity_id = parse_id(entity_id, "entityId")?;
        let credential_id = parse_id(credential_id, "credentialId")?;
        let key = credentials::reveal_shared_key(state, &auth, entity_id, credential_id)
            .await
            .map_err(gql_error)?;
        Ok(key.into())
    }

    /// Revoke one of an entity's credentials. A caller's own password is
    /// changed with `changeOwnPassword` instead.
    async fn revoke_credential(
        &self,
        ctx: &Context<'_>,
        entity_id: ID,
        credential_id: ID,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let entity_id = parse_id(entity_id, "entityId")?;
        let credential_id = parse_id(credential_id, "credentialId")?;
        credentials::revoke_credential(state, &auth, entity_id, credential_id)
            .await
            .map_err(gql_error)?;
        Ok(true)
    }
}

fn parse_credential_status(status: Option<&str>) -> Result<Option<CredentialStatus>> {
    match status {
        None => Ok(None),
        Some("active") => Ok(Some(CredentialStatus::Active)),
        Some("revocation_pending") => Ok(Some(CredentialStatus::RevocationPending)),
        Some("revoked") => Ok(Some(CredentialStatus::Revoked)),
        Some(other) => Err(gql_error(crate::error::AppError::bad_request(format!(
            "invalid status filter: {other} (expected 'active', 'revocation_pending', or 'revoked')"
        )))),
    }
}

fn scopes_into_model(
    scopes: Vec<AccessTokenScopeInput>,
) -> Result<Vec<token_model::AccessTokenScope>> {
    scopes
        .into_iter()
        .map(|input| {
            Ok(token_model::AccessTokenScope {
                model: input.model,
                action: input.action,
                tenant_id: input
                    .tenant_id
                    .map(|id| parse_id(id, "tenantId"))
                    .transpose()?,
                record_id: input
                    .record_id
                    .map(|id| parse_id(id, "recordId"))
                    .transpose()?,
            })
        })
        .collect()
}

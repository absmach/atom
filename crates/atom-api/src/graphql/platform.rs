//! Platform roles over GraphQL: roles a caller holds outside any tenant
//! (`atom-admin`), which the app's rules name as `context.platform_roles`.
//! Reading them is reading the platform, granting and revoking them
//! managing it.

use async_graphql::{Context, Object, Result, SimpleObject, ID};

use crate::{platform, platform_roles, state::AppState};

use super::auth::{gql_error, require_auth};
use super::types::parse_id;

#[derive(Default)]
pub struct PlatformQuery;

#[derive(Default)]
pub struct PlatformMutation;

/// A caller holding a platform role.
#[derive(SimpleObject)]
#[graphql(name = "PlatformRole")]
pub struct GqlPlatformRole {
    pub principal_id: ID,
    pub role: String,
    /// `"config"` when the bootstrap file provisions it: it changes there.
    pub managed_by: Option<String>,
    pub created_at: String,
}

impl From<platform_roles::PlatformRole> for GqlPlatformRole {
    fn from(r: platform_roles::PlatformRole) -> Self {
        Self {
            principal_id: ID(r.principal_id.to_string()),
            role: r.role,
            managed_by: r.managed_by,
            created_at: r.created_at.to_rfc3339(),
        }
    }
}

#[Object]
impl PlatformQuery {
    /// The platform roles held, by one caller when `principalId` is given.
    async fn platform_roles(
        &self,
        ctx: &Context<'_>,
        principal_id: Option<ID>,
    ) -> Result<Vec<GqlPlatformRole>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let principal = principal_id
            .map(|id| parse_id(id, "principalId"))
            .transpose()?;
        let roles = platform::platform_roles(state, &auth, principal)
            .await
            .map_err(gql_error)?;
        Ok(roles.into_iter().map(Into::into).collect())
    }
}

#[Object]
impl PlatformMutation {
    /// Give `principalId` the platform role `role`. True when it did not
    /// hold it already.
    async fn grant_platform_role(
        &self,
        ctx: &Context<'_>,
        principal_id: ID,
        role: String,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let principal = parse_id(principal_id, "principalId")?;
        let changed = platform::grant_platform_role(state, &auth, principal, role)
            .await
            .map_err(gql_error)?;
        Ok(changed.changed)
    }

    /// Take the platform role `role` from `principalId`. True when it held
    /// it. One the bootstrap file provisions changes only there.
    async fn revoke_platform_role(
        &self,
        ctx: &Context<'_>,
        principal_id: ID,
        role: String,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let principal = parse_id(principal_id, "principalId")?;
        let changed = platform::revoke_platform_role(state, &auth, principal, role)
            .await
            .map_err(gql_error)?;
        Ok(changed.changed)
    }
}

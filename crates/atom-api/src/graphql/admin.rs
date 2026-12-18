use async_graphql::{Context, Object, Result, ID};

use crate::{
    platform::{self, AuditFilter, ExpiringFilter},
    state::AppState,
};

use super::{
    auth::{gql_error, require_auth},
    types::{
        parse_id, parse_optional_audit_outcome, parse_optional_credential_kind, parse_optional_id,
        parse_optional_timestamp, AuditLog, AuditLogList, Credential, GqlAuditOutcome,
        GqlCredentialKind,
    },
};

#[derive(Default)]
pub struct AdminQuery;

#[Object]
impl AdminQuery {
    #[allow(clippy::too_many_arguments)]
    async fn audit_logs(
        &self,
        ctx: &Context<'_>,
        actor_entity_id: Option<ID>,
        tenant_id: Option<ID>,
        target_kind: Option<String>,
        target_id: Option<ID>,
        event: Option<String>,
        outcome: Option<GqlAuditOutcome>,
        from: Option<String>,
        to: Option<String>,
        limit: Option<i32>,
        offset: Option<i32>,
    ) -> Result<AuditLogList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let filter = AuditFilter {
            actor_entity_id: parse_optional_id(actor_entity_id, "actorEntityId")?,
            tenant_id: parse_optional_id(tenant_id, "tenantId")?,
            target_kind,
            target_id: parse_optional_id(target_id, "targetId")?,
            event,
            outcome: parse_optional_audit_outcome(outcome),
            from: parse_optional_timestamp(from, "from")?,
            to: parse_optional_timestamp(to, "to")?,
            limit: limit.map(i64::from),
            offset: offset.map(i64::from),
        };
        let logs = platform::audit_logs(state, &auth, filter)
            .await
            .map_err(gql_error)?;
        Ok(AuditLogList {
            items: logs.items.into_iter().map(AuditLog::from).collect(),
            total: logs.total,
        })
    }

    async fn entity_audit_logs(&self, ctx: &Context<'_>, entity_id: ID) -> Result<AuditLogList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let entity_id = parse_id(entity_id, "entityId")?;
        let logs = platform::entity_audit_logs(state, &auth, entity_id)
            .await
            .map_err(gql_error)?;
        Ok(AuditLogList {
            items: logs.items.into_iter().map(AuditLog::from).collect(),
            total: logs.total,
        })
    }

    async fn expiring_credentials(
        &self,
        ctx: &Context<'_>,
        days: Option<i32>,
        entity_id: Option<ID>,
        kind: Option<GqlCredentialKind>,
        limit: Option<i32>,
        offset: Option<i32>,
    ) -> Result<Vec<Credential>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let filter = ExpiringFilter {
            days: days.map(i64::from),
            entity_id: parse_optional_id(entity_id, "entityId")?,
            kind: parse_optional_credential_kind(kind),
            limit: limit.map(i64::from),
            offset: offset.map(i64::from),
        };
        let credentials = platform::expiring_credentials(state, &auth, filter)
            .await
            .map_err(gql_error)?;
        Ok(credentials
            .items
            .into_iter()
            .map(Credential::from)
            .collect())
    }
}

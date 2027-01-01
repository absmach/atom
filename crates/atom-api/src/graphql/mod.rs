pub mod admin;
pub mod auth;
pub mod authz;
pub mod certificates;
pub mod credentials;
pub mod deprecation_ext;
pub mod entities;
pub mod mutation;
pub(crate) mod null_variables_ext;
pub mod oauth;
pub mod operations;
pub mod pki_authorities;
pub mod platform;
pub mod query;
pub mod schema;
pub(crate) mod sent_ext;
pub mod tenants;
pub mod types;

use async_graphql::{
    parser::types::{DocumentOperations, OperationType, Selection},
    ErrorExtensionValues, Extensions, Request, Response, ServerError, Variables,
};
use async_graphql_axum::GraphQLResponse;
use axum::{extract::State, http::HeaderMap, Extension, Json};
use serde::Deserialize;

use crate::{
    auth::{
        authenticate_token, claim_of, require_trusted_origin, token_from_headers, AuthTokenSource,
        Caller,
    },
    error::AppError,
    rate_limit,
    request_id::RequestId,
    state::AppState,
};

pub use schema::{build_schema, schema_sdl, AtomSchema};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphqlHttpRequest {
    query: String,
    #[serde(default)]
    operation_name: Option<String>,
    #[serde(default)]
    variables: Option<Variables>,
    #[serde(default)]
    extensions: Option<Extensions>,
}

pub async fn graphql_handler(
    Extension(schema): Extension<AtomSchema>,
    Extension(request_id): Extension<RequestId>,
    client: Option<Extension<rate_limit::Client>>,
    caller: Option<Extension<Caller>>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<GraphqlHttpRequest>,
) -> GraphQLResponse {
    let admit = crate::view_as::admit_graphql;
    match request(&state, &headers, caller, client, &request_id, body, admit).await {
        Ok(req) => attach_error_metadata(schema.execute(req).await, &request_id).into(),
        Err(err) => graphql_error(err, &request_id),
    }
}

/// `body` as a request of whoever sent it. `admit` says whether someone who
/// views as another may make it.
pub(crate) async fn request(
    state: &AppState,
    headers: &HeaderMap,
    caller: Option<Extension<Caller>>,
    client: Option<Extension<rate_limit::Client>>,
    request_id: &RequestId,
    body: GraphqlHttpRequest,
    admit: fn(&str, Option<&str>) -> Result<(), AppError>,
) -> Result<Request, AppError> {
    let auth = match token_from_headers(headers) {
        Ok(Some((token, source))) => {
            if source == AuthTokenSource::Cookie {
                require_trusted_origin(headers, &state.config)?;
            }
            match authenticate_token(state, token).await {
                Ok(mut auth) => {
                    auth.claim = claim_of(headers);
                    if source == AuthTokenSource::Cookie {
                        let caller = caller.map(|c| c.0).unwrap_or_default();
                        caller.check(headers, auth.entity_id)?;
                    }
                    Some(auth)
                }
                Err(err) => {
                    // Many GraphQL clients attach a stored bearer token to every
                    // request via a global interceptor, so a client can't always
                    // omit Authorization once its access JWT has expired.
                    // Recognize only an unambiguous solo `refreshToken` request
                    // via the real parser and let it through without AuthContext;
                    // any other shape keeps today's strict behavior.
                    if is_solely_refresh_token_mutation(&body.query, body.operation_name.as_deref())
                    {
                        None
                    } else {
                        return Err(err);
                    }
                }
            }
        }
        Ok(None) => None,
        Err(err) => return Err(err),
    };

    if auth.as_ref().is_some_and(|a| a.viewer.is_some()) {
        let name = body.operation_name.as_deref();
        admit(&body.query, name)?;
    }

    let mut req = Request::new(body.query).data(request_id.clone());
    if let Some(Extension(client)) = client {
        req = req.data(client);
    }
    if let Some(operation_name) = body.operation_name {
        req = req.operation_name(operation_name);
    }
    if let Some(variables) = body.variables {
        req = req.variables(variables);
    }
    if let Some(extensions) = body.extensions {
        req.extensions = extensions;
    }
    if let Some(auth) = auth {
        // The access-token ceiling rides inside AuthContext and is enforced
        // explicitly by each gate; no request wrapper needed.
        req = req.data(auth);
    }
    Ok(req)
}

/// True only for a request whose sole top-level selection is a single
/// `refreshToken` mutation field — no sibling fields, fragments, or aliasing
/// tricks. Uses the real GraphQL parser rather than string matching so a
/// crafted query can't smuggle another operation past this check.
fn is_solely_refresh_token_mutation(query: &str, operation_name: Option<&str>) -> bool {
    let Ok(doc) = async_graphql::parser::parse_query(query) else {
        return false;
    };
    let op = match &doc.operations {
        DocumentOperations::Single(op) => Some(op),
        DocumentOperations::Multiple(map) => operation_name.and_then(|name| map.get(name)),
    };
    let Some(op) = op else {
        return false;
    };
    if op.node.ty != OperationType::Mutation {
        return false;
    }
    let items = &op.node.selection_set.node.items;
    items.len() == 1
        && matches!(
            &items[0].node,
            Selection::Field(field) if field.node.name.node.as_str() == "refreshToken"
        )
}

/// Builds the GraphQL error envelope for a failure that happens *before*
/// `schema.execute` ever runs (bad token, untrusted cookie origin) — so no
/// extension hook in the schema's execution chain ever sees it. Derives the
/// full public contract from `AppError::public_contract` (issue #101), the
/// same mapping `graphql::auth::gql_error` uses for in-resolver failures.
pub(crate) fn graphql_error(err: AppError, request_id: &RequestId) -> GraphQLResponse {
    let contract = err.public_contract();
    let mut extensions = ErrorExtensionValues::default();
    extensions.set("code", contract.code.as_str());
    extensions.set("retryable", contract.retryable);
    if let Some(retry_after_secs) = contract.retry_after_secs {
        extensions.set("retryAfterSeconds", retry_after_secs);
    }
    extensions.set("requestId", request_id.as_str());
    let error = ServerError {
        message: contract.message,
        source: None,
        locations: Vec::new(),
        path: Vec::new(),
        extensions: Some(extensions),
    };
    Response::from_errors(vec![error]).into()
}

/// Stamps `extensions.requestId` on every error in the response, and — for
/// any error that does not already carry a `code` (async-graphql's own
/// parse/validation/depth/complexity/introspection-disabled failures, which
/// never reach a resolver or `gql_error`) — a default `BAD_REQUEST`,
/// non-retryable code. Errors `gql_error` already coded (the overwhelming
/// majority — every resolver failure) are left exactly as set; this only
/// adds `requestId` to those. See `api/v1/graphql-error-contract.md`.
pub(crate) fn attach_error_metadata(mut response: Response, request_id: &RequestId) -> Response {
    for error in &mut response.errors {
        let extensions = error
            .extensions
            .get_or_insert_with(ErrorExtensionValues::default);
        if extensions.get("code").is_none() {
            extensions.set("code", "BAD_REQUEST");
            extensions.set("retryable", false);
        }
        extensions.set("requestId", request_id.as_str());
    }
    response
}

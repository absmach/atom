//! What a superadmin may ask for while reading as a user
//! ([`atom_domain::view_as`]): the routes and GraphQL fields listed here, and
//! nothing else. One that is added to Atom is refused until it is listed.

use async_graphql::parser::{
    parse_query,
    types::{DocumentOperations, OperationType, Selection},
};
use axum::{
    body::Body,
    extract::{MatchedPath, State},
    http::{header, HeaderValue, Method, Request, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

use crate::{
    auth::{
        forget_caller, require_trusted_origin, says_viewing, token_from_headers, AuthTokenSource,
    },
    error::AppError,
    identity::handlers::clear_view_cookie,
    state::AppState,
};
use atom_domain::view_as;

/// The routes that only read. None answers with a credential, an invitation
/// or a link that works without signing in, and none runs an app's own code.
pub const READS: [(Method, &str); 30] = [
    (Method::GET, "/health"),
    (Method::GET, "/health/live"),
    (Method::GET, "/health/ready"),
    (Method::GET, "/system/health"),
    (Method::GET, "/auth/public-config"),
    (Method::GET, "/auth/session"),
    (Method::POST, "/graphql"),
    (Method::POST, "/app/graphql"),
    (Method::GET, "/app/models"),
    (Method::POST, "/app/list"),
    (Method::POST, "/app/get"),
    (Method::POST, "/app/summary"),
    (Method::POST, "/app/check"),
    (Method::POST, "/app/explain"),
    (Method::POST, "/app/access"),
    (Method::GET, "/app/members"),
    (Method::GET, "/app/grants"),
    (Method::GET, "/app/holders"),
    (Method::GET, "/app/jobs"),
    (Method::GET, "/files/:id"),
    (Method::GET, "/tenants"),
    (Method::GET, "/tenants/:id"),
    (Method::GET, "/tenants/:id/my-roles"),
    (Method::GET, "/tenants/:id/members"),
    (Method::GET, "/memberships"),
    (Method::GET, "/entities"),
    (Method::GET, "/entities/:id"),
    (Method::GET, "/entities/:id/owned"),
    (Method::GET, "/audit-logs"),
    (Method::GET, "/entities/:id/audit-logs"),
];

/// The same in GraphQL: the fields of a query.
const FIELDS: [&str; 12] = [
    "__typename",
    "health",
    "tenants",
    "tenant",
    "myTenantRoles",
    "tenantMembers",
    "memberships",
    "entities",
    "entity",
    "ownedEntities",
    "auditLogs",
    "entityAuditLogs",
];

/// Ends the viewing, as it ends any session.
const END: (Method, &str) = (Method::POST, "/auth/logout");
const SESSION: (Method, &str) = (Method::GET, "/auth/session");
/// Signing in, whoever the browser was before.
const SIGN_IN: [(Method, &str); 2] = [
    (Method::POST, "/auth/login"),
    (Method::POST, "/auth/oauth/exchange"),
];

fn refused() -> AppError {
    AppError::Denied("you are viewing as someone else, which only reads".into())
}

/// Serves a request that comes with a viewing's token: only what is listed,
/// recorded with both people, over connections that cannot write.
pub async fn middleware(State(state): State<AppState>, req: Request<Body>, next: Next) -> Response {
    let (token, source) = match token_from_headers(req.headers()) {
        Ok(Some((token, source))) if says_viewing(token) => (token.to_string(), source),
        _ => return next.run(req).await,
    };
    let auth = match view_as::authenticate(&state, &token).await {
        Ok(auth) => auth,
        Err(AppError::Unauthorized(_)) if source == AuthTokenSource::Cookie => {
            return ended(&state, req, next).await
        }
        Err(error) => return error.into_response(),
    };
    let route = req.extensions().get::<MatchedPath>().map(|p| p.as_str());
    let method = match req.method() {
        &Method::HEAD => Method::GET,
        method => method.clone(),
    };
    let is = |(m, path): &(Method, &str)| *m == method && Some(*path) == route;
    if is(&END) {
        return view_as::ending(auth, next.run(req)).await;
    }
    let reads = READS.iter().any(is);
    view_as::record(&state, &auth, method.as_str(), req.uri().path(), reads).await;
    if !reads {
        return refused().into_response();
    }
    match view_as::reading(&state, auth, next.run(req)).await {
        Some(response) => response,
        None => AppError::service_unavailable("there is no read-only database connection")
            .into_response(),
    }
}

/// Serves a browser whose viewing has ended, as nobody. A page that is still
/// open shows what the user saw, so its next request must not be made with the
/// superadmin's own session. That is there again once the superadmin ends the
/// viewing, or signs in.
async fn ended(state: &AppState, mut req: Request<Body>, next: Next) -> Response {
    let (session, end, signs_in) = {
        let route = req.extensions().get::<MatchedPath>().map(|p| p.as_str());
        let is = |(m, path): &(Method, &str)| m == req.method() && Some(*path) == route;
        (is(&SESSION), is(&END), SIGN_IN.iter().any(is))
    };
    if session {
        return Json(json!({ "authenticated": false, "viewingEnded": true })).into_response();
    }
    if end {
        return match require_trusted_origin(req.headers(), &state.config) {
            Ok(()) => forgotten(
                state,
                Json(json!({ "authenticated": false })).into_response(),
            ),
            Err(error) => error.into_response(),
        };
    }
    forget_caller(req.headers_mut());
    let response = next.run(req).await;
    match response.status() {
        status if signs_in && status.is_success() => forgotten(state, response),
        StatusCode::UNAUTHORIZED if !signs_in => {
            AppError::unauthorized("the viewing has ended").into_response()
        }
        _ => response,
    }
}

/// Has the browser forget the viewing with this answer.
fn forgotten(state: &AppState, mut response: Response) -> Response {
    if let Ok(cookie) = HeaderValue::from_str(&clear_view_cookie(&state.config)) {
        response.headers_mut().append(header::SET_COOKIE, cookie);
    }
    response
}

/// Refuses a GraphQL request that is not a query of listed fields alone.
pub fn admit_graphql(query: &str, operation_name: Option<&str>) -> Result<(), AppError> {
    admit(query, operation_name, |field| FIELDS.contains(&field))
}

/// The same for the app's own GraphQL, whose queries are all reads of its
/// records.
pub fn admit_app_graphql(query: &str, operation_name: Option<&str>) -> Result<(), AppError> {
    admit(query, operation_name, |_| true)
}

fn admit(
    query: &str,
    operation_name: Option<&str>,
    listed: impl Fn(&str) -> bool,
) -> Result<(), AppError> {
    let doc = parse_query(query).map_err(|e| AppError::bad_request(e.to_string()))?;
    let operation = match &doc.operations {
        DocumentOperations::Single(op) => Some(op),
        // The one that will run: a single one needs no name.
        DocumentOperations::Multiple(map) => match operation_name {
            Some(name) => map.get(name),
            None if map.len() == 1 => map.values().next(),
            None => None,
        },
    };
    let admitted = operation.is_some_and(|op| {
        op.node.ty == OperationType::Query
            && (op.node.selection_set.node.items.iter()).all(|item| match &item.node {
                Selection::Field(f) => listed(f.node.name.node.as_str()),
                _ => false,
            })
    });
    match admitted {
        true => Ok(()),
        false => Err(refused()),
    }
}

#[cfg(test)]
mod tests {
    use super::{admit_app_graphql, admit_graphql};

    #[test]
    fn only_queries_of_listed_fields_are_let_through() {
        for ok in [
            "{ tenants { total } }",
            "query A($id: ID!) { entity(id: $id) { name } me: memberships { total } }",
        ] {
            assert!(admit_graphql(ok, None).is_ok(), "{ok}");
        }
        for no in [
            "mutation { createTenant(input: {}) { id } }",
            "mutation { logout }",
            "{ credentials(entityId: \"x\") { id } }",
            "{ entity: accessTokens { items { id } } }",
            "{ ...F } fragment F on QueryRoot { credentials(entityId: \"x\") { id } }",
            "{ ... on QueryRoot { accessTokens { total } } }",
            "query A { tenants { total } } query B { accessTokens { total } }",
            "subscription { x }",
        ] {
            assert!(admit_graphql(no, None).is_err(), "{no}");
        }
        let two = "query A { tenants { total } } mutation B { logout }";
        assert!(admit_graphql(two, Some("A")).is_ok());
        assert!(admit_graphql(two, Some("B")).is_err());
        assert!(admit_app_graphql("{ notes { nodes { id } } }", None).is_ok());
        assert!(admit_app_graphql("mutation { deleteNote(id: 1) { id } }", None).is_err());
    }
}

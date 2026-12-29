//! GraphQL made for the app: `/app/graphql` has the app's own models,
//! related records and operations, with types. It is a way in to the calls of
//! [`crate::app`], which decide everything: a request becomes a list, a get or
//! a write of theirs, with their rules, limits, events and callouts.
//!
//! Atom's own GraphQL, for users, tenants and keys, is [`crate::graphql`].

mod names;
mod read;
mod types;
mod write;

use std::sync::OnceLock;

use async_graphql::dynamic::{Schema, SchemaBuilder, SchemaError};
use async_graphql_axum::GraphQLResponse;
use axum::{extract::State, http::HeaderMap, Extension, Json};

use crate::auth::Caller;
use crate::config::GraphqlLimitConfig;
use crate::error::AppError;
use crate::graphql::{self, GraphqlHttpRequest};
use crate::rate_limit;
use crate::request_id::RequestId;
use crate::state::AppState;
use names::Catalog;
use proton_core::operations::Operation;

/// The GraphQL of an app. What names its types lasts as long as the process,
/// as the app does.
fn made_for(
    app: &'static proton_core::Schema,
    operations: &'static [Operation],
) -> Result<SchemaBuilder, SchemaError> {
    let catalog = Box::leak(Box::new(Catalog::new(app, operations)));
    Ok(types::build(catalog)?.disable_suggestions())
}

/// The schema of this Atom's app, made when first asked for: an app that does
/// not use it starts without it.
fn schema(limits: &GraphqlLimitConfig) -> Result<&'static Schema, AppError> {
    static SCHEMA: OnceLock<Result<Schema, String>> = OnceLock::new();
    let made = SCHEMA.get_or_init(|| {
        let app = atom_app::atom_project().map_err(|e| e.to_string())?;
        let schema = made_for(app.schema(), app.operations()).map_err(|e| e.to_string())?;
        schema
            .limit_depth(limits.max_depth)
            .limit_complexity(limits.max_complexity)
            .extension(graphql::null_variables_ext::NullVariablesExtensionFactory)
            .finish()
            .map_err(|e| e.to_string())
    });
    (made.as_ref()).map_err(|e| AppError::Internal(anyhow::anyhow!("the app's GraphQL: {e}")))
}

/// `POST /app/graphql`.
pub async fn handler(
    Extension(request_id): Extension<RequestId>,
    client: Option<Extension<rate_limit::Client>>,
    caller: Option<Extension<Caller>>,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<GraphqlHttpRequest>,
) -> GraphQLResponse {
    let limits = state.config.graphql_limits;
    let schema = match schema(&limits) {
        Ok(schema) => schema,
        Err(e) => return graphql::graphql_error(e, &request_id),
    };
    let admit = crate::view_as::admit_app_graphql;
    let request =
        graphql::request(&state, &headers, caller, client, &request_id, body, admit).await;
    let mut request = match request {
        Ok(request) => request.data(state),
        Err(e) => return graphql::graphql_error(e, &request_id),
    };
    if !limits.introspection_enabled {
        request = request.disable_introspection();
    }
    let response = schema.execute(request).await;
    // The library says nothing at all to a question about the schema then.
    if response.errors.is_empty() && response.data == async_graphql::Value::Null {
        let off = "introspection is off: ATOM_GRAPHQL_INTROSPECTION_ENABLED=true turns it on";
        return graphql::graphql_error(AppError::bad_request(off), &request_id);
    }
    graphql::attach_error_metadata(response, &request_id).into()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// The GraphQL of an example, as text.
    fn sdl(example: &str) -> String {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let project = proton_core::project::load(&dir.join(example)).expect("the example");
        let operations = Box::leak(Box::new(project.operations));
        let schema = Box::leak(Box::new(project.schema.expect("its schema")));
        let made = super::made_for(schema, operations).and_then(|s| s.finish());
        made.unwrap_or_else(|e| panic!("{example}: {e}")).sdl()
    }

    #[test]
    fn every_example_has_a_graphql_of_its_own() {
        let shop = sdl("shop");
        for part in [
            "\ntype Item {\n\tid: ID!\n\tname: String!\n\tprice: Long!\n\tshop: Shop\n\tshopId: ID!\n",
            "\n\titems(\t\tfilter: ItemFilter,\t\tsort: ItemSort,",
            "): ItemPage!\n",
            "): Item\n",
            "\n\titemReserve(",
            "note: String,\t\tquantity: Long!,",
            "): ReservationWritten!\n",
        ] {
            assert!(shop.contains(part), "{part}\n{shop}");
        }
        // Customers take from the stock only by the operation.
        assert!(!shop.contains("createReservation("), "{shop}");
        for example in ["lending", "magistrala", "proton-app"] {
            assert!(sdl(example).contains("type Mutation"), "{example}");
        }
    }
}

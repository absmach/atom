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
            .extension(graphql::sent_ext::SentExtensionFactory { queries: false })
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
        Ok(request) => request.data(state).data(read::Left::default()),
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
        sdl_of(&dir.join(example))
    }

    fn sdl_of(dir: &Path) -> String {
        let project = proton_core::project::load(dir).expect("the project");
        let operations = Box::leak(Box::new(project.operations));
        let schema = Box::leak(Box::new(project.schema.expect("its schema")));
        let made = super::made_for(schema, operations).and_then(|s| s.finish());
        made.unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .sdl()
    }

    /// The files of the shop, with some changed.
    fn shop_with(name: &str, changes: &[(&str, &str, &str)]) -> std::path::PathBuf {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/shop");
        let to = std::env::temp_dir().join(format!("atom-{name}-{}", std::process::id()));
        for dir in ["schema", "operations"] {
            std::fs::create_dir_all(to.join(dir)).unwrap();
            for file in std::fs::read_dir(from.join(dir)).unwrap() {
                let file = file.unwrap();
                if file.file_type().unwrap().is_file() {
                    std::fs::copy(file.path(), to.join(dir).join(file.file_name())).unwrap();
                }
            }
        }
        std::fs::copy(from.join("proton.toml"), to.join("proton.toml")).unwrap();
        for (file, old, new) in changes {
            let text = std::fs::read_to_string(to.join(file)).unwrap();
            assert!(text.contains(old), "{file}: {old}");
            std::fs::write(to.join(file), text.replacen(old, new, 1)).unwrap();
        }
        to
    }

    #[test]
    fn what_would_have_one_name_gets_two() {
        let models = "schema/app.cedarschema";
        let dir = shop_with(
            "graphql-names",
            &[
                // An enum's filter, and a model.
                (models, "@tenant\n", "entity Color enum [\"red\"];\nentity ColorFilter in [Shop] { shop: Shop, name: String };\n@tenant\n"),
                (models, "  price: Long,", "  price: Long,\n  color?: Color,"),
                // Two operations, and one that is called as a write is.
                (models, "action \"reserve\"", "entity Create in [Shop] { shop: Shop };\naction \"item\" appliesTo { principal: [Human], resource: [Create] };\naction \"Reserve\", \"reserve\""),
                ("proton.toml", "[operations.\"Item.reserve\"]", "[operations.\"Item.Reserve\"]\nresult = \"Item\"\nhandler = \"operations/reserve.ts#reserve\"\n[operations.\"Create.item\"]\nresult = \"Create\"\nhandler = \"operations/reserve.ts#reserve\"\n[operations.\"Item.reserve\"]"),
            ],
        );
        let made = sdl_of(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        for part in [
            "\ntype ColorFilter {",
            "\ninput ColorFilter_ {",
            "\ncolor: ColorFilter_",
            "\nitemReserve(",
            "\nitemReserve_(",
            "\ncreateItem(",
            "\ncreateItem_(",
        ] {
            assert!(made.replace('\t', "").contains(part), "{part}\n{made}");
        }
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
            "): ItemReserveResult!\n",
            "\ntype ItemReserveResult {\n\tremaining: Long!\n\treservation: ReservationWritten!\n\ttotal: Long!\n}\n",
            "\n\tallowed(actions: [ItemAction!]!): [ItemAction!]!\n",
            "\n\tRESERVE\n",
            "\n\tUPDATE_PRICE\n",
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

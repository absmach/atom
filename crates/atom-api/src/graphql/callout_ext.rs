//! async-graphql extension that fires per-op callouts before executing.
//!
//! Registered once in `schema.rs`. In `parse_query` we walk the parsed
//! document, resolve variables against the request's `Variables`, and record
//! one pending callout per top-level field that has a matching entry in
//! `CalloutService`. In `execute` we run the callout chain sequentially; a
//! single DENY short-circuits the whole request with a GraphQL error carrying
//! the callout's reason and the endpoint id that denied.
//!
//! We can't run callouts inside `resolve` because `ExtensionContext` in
//! async-graphql 7.2 does not expose the request's `Variables` to that hook.
//! `parse_query` receives them explicitly, so this is where argument
//! resolution happens.
//!
//! Ordering: the extension runs *after* `graphql_handler` puts `AuthContext`
//! into request data, so `actor` is populated. It runs *before* any resolver
//! body, so scope gates / PDP / repo mutations only execute on ALLOW.

use std::{
    collections::HashSet,
    convert::Infallible,
    sync::{Arc, Mutex},
};

use async_graphql::{
    extensions::{Extension, ExtensionContext, ExtensionFactory, NextExecute, NextParseQuery},
    parser::types::{
        DocumentOperations, ExecutableDocument, Field, OperationDefinition, Selection,
    },
    Name, Response, ServerError, ServerResult, Variables,
};
use async_graphql_value::ConstValue;
use serde_json::Value as JsonValue;

use crate::{
    auth::AuthContext,
    graphql::auth::gql_error,
    operation::{self, SHARED},
    state::AppState,
};

/// Factory registered on the schema builder. Reused across requests.
pub struct CalloutExtensionFactory;

impl ExtensionFactory for CalloutExtensionFactory {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(CalloutExtension {
            pending: Mutex::new(PendingByOperation::default()),
        })
    }
}

#[derive(Default)]
struct PendingByOperation {
    /// Callouts to run when a specific named operation executes.
    named: std::collections::HashMap<String, Vec<Pending>>,
    /// Callouts to run for the single anonymous operation.
    anonymous: Vec<Pending>,
}

struct Pending {
    resolver: String,
    args: JsonValue,
}

struct CalloutExtension {
    pending: Mutex<PendingByOperation>,
}

#[async_trait::async_trait]
impl Extension for CalloutExtension {
    async fn parse_query(
        &self,
        ctx: &ExtensionContext<'_>,
        query: &str,
        variables: &Variables,
        next: NextParseQuery<'_>,
    ) -> ServerResult<ExecutableDocument> {
        let doc = next.run(ctx, query, variables).await?;
        let Some(state) = ctx.data_opt::<AppState>() else {
            return Ok(doc);
        };
        let mut pending = self.pending.lock().expect("callout pending mutex");
        match &doc.operations {
            DocumentOperations::Single(op) => {
                pending.anonymous = pending_callouts(state, &doc, &op.node, variables);
            }
            DocumentOperations::Multiple(map) => {
                for (name, op) in map {
                    let list = pending_callouts(state, &doc, &op.node, variables);
                    if !list.is_empty() {
                        pending.named.insert(name.to_string(), list);
                    }
                }
            }
        }
        Ok(doc)
    }

    async fn execute(
        &self,
        ctx: &ExtensionContext<'_>,
        operation_name: Option<&str>,
        next: NextExecute<'_>,
    ) -> Response {
        let Some(state) = ctx.data_opt::<AppState>() else {
            return next.run(ctx, operation_name).await;
        };
        let pending = self
            .pending
            .lock()
            .expect("callout pending mutex")
            .take_for(operation_name);
        if pending.is_empty() {
            return next.run(ctx, operation_name).await;
        }
        let auth = ctx.data_opt::<AuthContext>().cloned().unwrap_or_default();
        for p in pending {
            let asked = operation::callout(state, &auth, &p.resolver, || p.args).await;
            if let Err(refused) = asked {
                let refused = gql_error(refused);
                return Response::from_errors(vec![ServerError {
                    message: refused.message,
                    source: None,
                    locations: Vec::new(),
                    path: Vec::new(),
                    extensions: refused.extensions,
                }]);
            }
        }
        next.run(ctx, operation_name).await
    }
}

impl PendingByOperation {
    fn take_for(&mut self, operation_name: Option<&str>) -> Vec<Pending> {
        match operation_name {
            Some(name) => self.named.remove(name).unwrap_or_default(),
            None => std::mem::take(&mut self.anonymous),
        }
    }
}

/// The callouts `op` needs: one per top-level field with a callout
/// configured, also when a fragment selects the field.
fn pending_callouts(
    state: &AppState,
    doc: &ExecutableDocument,
    op: &OperationDefinition,
    variables: &Variables,
) -> Vec<Pending> {
    let variable = |name: &Name| {
        let default = || {
            let mut definitions = op.variable_definitions.iter();
            let definition = definitions.find(|d| d.node.name.node == *name)?;
            definition.node.default_value().cloned()
        };
        variables.get(name).cloned().or_else(default)
    };
    let mut out = Vec::new();
    let mut spread = HashSet::new();
    let mut selections = vec![&op.selection_set.node];
    while let Some(selection) = selections.pop() {
        for item in &selection.items {
            match &item.node {
                Selection::Field(field) => {
                    let name = field.node.name.node.as_str();
                    // A shared operation asks for itself.
                    let asks_itself = SHARED.contains(&name);
                    if !asks_itself && state.callouts.operation(name).is_some() {
                        out.push(Pending {
                            resolver: name.to_string(),
                            args: field_args_to_json(&field.node, &variable),
                        });
                    }
                }
                Selection::InlineFragment(f) => selections.push(&f.node.selection_set.node),
                // Once each: the document is not validated yet, so a fragment
                // may still contain itself.
                Selection::FragmentSpread(f) => {
                    let name = &f.node.fragment_name.node;
                    if let (true, Some(f)) = (spread.insert(name), doc.fragments.get(name)) {
                        selections.push(&f.node.selection_set.node);
                    }
                }
            }
        }
    }
    out
}

fn field_args_to_json(field: &Field, variable: &dyn Fn(&Name) -> Option<ConstValue>) -> JsonValue {
    let mut out = serde_json::Map::new();
    for (name, value) in &field.arguments {
        // A variable with no value is null; the rest of the argument stays.
        let value = value
            .node
            .clone()
            .into_const_with::<Infallible>(|var| Ok(variable(&var).unwrap_or(ConstValue::Null)))
            .unwrap_or_else(|never| match never {});
        let json = value.into_json().unwrap_or(JsonValue::Null);
        out.insert(name.node.to_string(), json);
    }
    JsonValue::Object(out)
}

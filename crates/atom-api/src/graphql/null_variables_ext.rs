//! Refuses `null` for a variable whose type does not allow it. async-graphql
//! takes it for one that was not sent, so a filter declared `$id: ID!` was
//! dropped and the list answered for everybody.

use std::sync::Arc;

use async_graphql::{
    extensions::{Extension, ExtensionContext, ExtensionFactory, NextPrepareRequest},
    parser::types::DocumentOperations,
    Name, Request, ServerError, ServerResult, Value,
};

pub struct NullVariablesExtensionFactory;

impl ExtensionFactory for NullVariablesExtensionFactory {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(NullVariablesExtension)
    }
}

struct NullVariablesExtension;

#[async_trait::async_trait]
impl Extension for NullVariablesExtension {
    async fn prepare_request(
        &self,
        ctx: &ExtensionContext<'_>,
        request: Request,
        next: NextPrepareRequest<'_>,
    ) -> ServerResult<Request> {
        let mut request = next.run(ctx, request).await?;
        let nulls: Vec<Name> = request
            .variables
            .iter()
            .filter(|(_, value)| **value == Value::Null)
            .map(|(name, _)| name.clone())
            .collect();
        if !nulls.is_empty() {
            refuse(&nulls, &mut request)?;
        }
        Ok(request)
    }
}

fn refuse(nulls: &[Name], request: &mut Request) -> ServerResult<()> {
    let chosen = request.operation_name.clone();
    // Kept in the request, which is then not parsed again.
    let operation = match &request.parsed_query()?.operations {
        DocumentOperations::Single(operation) => Some(operation),
        DocumentOperations::Multiple(operations) => match chosen {
            Some(name) => operations.get(name.as_str()),
            None => operations.values().next(),
        },
    };
    for definition in operation.map_or(&[][..], |o| &o.node.variable_definitions) {
        let (name, ty) = (&definition.node.name.node, &definition.node.var_type.node);
        if !ty.nullable && nulls.contains(name) {
            return Err(ServerError::new(
                format!("Variable \"${name}\" of type \"{ty}\" must not be null."),
                Some(definition.pos),
            ));
        }
    }
    Ok(())
}

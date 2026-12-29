//! Holds a request to what was sent, where async-graphql does not. For a
//! variable that was left out it has a null, which clears a value, so what
//! such a variable stands for is left out as well. And it runs a mutation as
//! often as it is there, though the answer has it once: that is refused before
//! anything is written.

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use async_graphql::{
    extensions::{
        Extension, ExtensionContext, ExtensionFactory, NextParseQuery, NextPrepareRequest,
    },
    parser::types::{
        DocumentOperations, ExecutableDocument, OperationType, Selection, SelectionSet,
    },
    Name, Request, ServerError, ServerResult, Variables,
};
use async_graphql_value::Value;

pub struct SentExtensionFactory {
    /// Leave out what was not sent of a query too. An app's filter refuses it
    /// instead: with less asked of a record, it would find more.
    pub queries: bool,
}

impl ExtensionFactory for SentExtensionFactory {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(SentExtension {
            queries: self.queries,
            chosen: OnceLock::new(),
        })
    }
}

struct SentExtension {
    queries: bool,
    /// The operation of the document that the request names.
    chosen: OnceLock<String>,
}

#[async_trait::async_trait]
impl Extension for SentExtension {
    async fn prepare_request(
        &self,
        ctx: &ExtensionContext<'_>,
        request: Request,
        next: NextPrepareRequest<'_>,
    ) -> ServerResult<Request> {
        let request = next.run(ctx, request).await?;
        if let Some(name) = &request.operation_name {
            let _ = self.chosen.set(name.clone());
        }
        Ok(request)
    }

    async fn parse_query(
        &self,
        ctx: &ExtensionContext<'_>,
        query: &str,
        variables: &Variables,
        next: NextParseQuery<'_>,
    ) -> ServerResult<ExecutableDocument> {
        let mut document = next.run(ctx, query, variables).await?;
        only(&mut document, self.chosen.get().map(String::as_str));
        twice(&document)?;
        leave_out_unsent(&mut document, variables, self.queries);
        Ok(document)
    }
}

/// Refuse a mutation that is there twice under one name.
pub(super) fn twice(document: &ExecutableDocument) -> ServerResult<()> {
    for (_, operation) in document.operations.iter() {
        if operation.node.ty == OperationType::Mutation {
            let mut root = Root {
                document,
                seen: HashSet::new(),
                skip: HashSet::new(),
            };
            root.once(&operation.node.selection_set.node)?;
        }
    }
    Ok(())
}

/// The fields of a mutation, by their names in the answer.
struct Root<'a> {
    document: &'a ExecutableDocument,
    seen: HashSet<&'a str>,
    /// Fragments that are being read, a cycle of which is for the validation
    /// to refuse, and those without a field, which are not read again.
    skip: HashSet<&'a str>,
}

impl<'a> Root<'a> {
    /// Refuse a second field of one name.
    fn once(&mut self, set: &'a SelectionSet) -> ServerResult<()> {
        for selection in &set.items {
            match &selection.node {
                Selection::Field(field) => {
                    let key = field.node.response_key().node.as_str();
                    if !field.node.name.node.starts_with("__") && !self.seen.insert(key) {
                        let says = format!(
                            "`{key}` is there twice: ask for it once, or give one of them an alias"
                        );
                        return Err(ServerError::new(says, Some(field.pos)));
                    }
                }
                Selection::InlineFragment(of) => self.once(&of.node.selection_set.node)?,
                Selection::FragmentSpread(of) => {
                    let name = &of.node.fragment_name.node;
                    let Some(of) = self.document.fragments.get(name) else {
                        continue;
                    };
                    if self.skip.insert(name) {
                        let before = self.seen.len();
                        self.once(&of.node.selection_set.node)?;
                        if self.seen.len() > before {
                            self.skip.remove(name.as_str());
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// Leave only the operation that runs, and the fragments it uses. What was sent
/// is for that one: another may share a fragment with it, and need a variable
/// there that this one leaves out.
fn only(document: &mut ExecutableDocument, chosen: Option<&str>) {
    let DocumentOperations::Multiple(operations) = &mut document.operations else {
        return;
    };
    // One that is not there is for the library to refuse.
    let Some(name) = chosen.filter(|name| operations.contains_key(*name)) else {
        return;
    };
    if operations.len() == 1 {
        return;
    }
    operations.retain(|other, _| other == name);
    let mut used: HashSet<Name> = HashSet::new();
    let mut next: Vec<&SelectionSet> = (operations.values())
        .map(|of| &of.node.selection_set.node)
        .collect();
    while let Some(set) = next.pop() {
        for selection in &set.items {
            match &selection.node {
                Selection::Field(of) => next.push(&of.node.selection_set.node),
                Selection::InlineFragment(of) => next.push(&of.node.selection_set.node),
                Selection::FragmentSpread(of) => {
                    let name = &of.node.fragment_name.node;
                    if used.insert(name.clone()) {
                        let of = document.fragments.get(name);
                        next.extend(of.map(|of| &of.node.selection_set.node));
                    }
                }
            }
        }
    }
    document.fragments.retain(|name, _| used.contains(name));
}

fn leave_out_unsent(document: &mut ExecutableDocument, variables: &Variables, queries: bool) {
    let operation = match &mut document.operations {
        DocumentOperations::Single(operation) => operation,
        DocumentOperations::Multiple(all) if all.len() == 1 => match all.values_mut().next() {
            Some(operation) => operation,
            None => return,
        },
        // Which one runs was not said: that is refused.
        DocumentOperations::Multiple(_) => return,
    };
    let operation = &mut operation.node;
    if !queries && operation.ty != OperationType::Mutation {
        return;
    }
    let mut unsent = HashSet::new();
    // One that is used nowhere any more would be refused.
    operation.variable_definitions.retain(|d| {
        let d = &d.node;
        let sent = variables.contains_key(&d.name.node) || d.default_value.is_some();
        let left_out = d.var_type.node.nullable && !sent;
        if left_out {
            unsent.insert(d.name.node.clone());
        }
        !left_out
    });
    prune(&mut operation.selection_set.node, &unsent);
    for fragment in document.fragments.values_mut() {
        prune(&mut fragment.node.selection_set.node, &unsent);
    }
}

fn prune(set: &mut SelectionSet, unsent: &HashSet<Name>) {
    if unsent.is_empty() {
        return;
    }
    for selection in &mut set.items {
        match &mut selection.node {
            Selection::Field(field) => {
                let arguments = &mut field.node.arguments;
                arguments.retain_mut(|(_, value)| !left_out(&mut value.node, unsent));
                prune(&mut field.node.selection_set.node, unsent);
            }
            Selection::InlineFragment(of) => prune(&mut of.node.selection_set.node, unsent),
            Selection::FragmentSpread(_) => {}
        }
    }
}

/// Whether nothing was sent for `value`; else only the parts of it are left
/// out. An item of a list keeps its place, as null.
fn left_out(value: &mut Value, unsent: &HashSet<Name>) -> bool {
    match value {
        Value::Variable(name) => return unsent.contains(name),
        Value::List(items) => {
            for item in items {
                if left_out(item, unsent) {
                    *item = Value::Null;
                }
            }
        }
        Value::Object(fields) => fields.retain(|_, value| !left_out(value, unsent)),
        _ => {}
    }
    false
}

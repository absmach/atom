//! The writes of the app's records and its operations: each is the call that
//! REST makes, and its answer can read the record that was written.

use async_graphql::dynamic::{FieldValue, ResolverContext};
use async_graphql::{Error, SelectionField, Value as Gql};
use proton_core::api::{Kind, Value as Described};
use proton_core::operations::{Answer, InputType, Operation};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::names::{Catalog, Of};
use super::read::{self, Args};
use crate::app::{
    self, CreateRequest, DeleteRequest, ExecuteRequest, MemberRequest, UpdateRequest,
};
use crate::graphql::auth::gql_error;

/// What a mutation does.
#[derive(Clone, Copy)]
pub enum Do<'a> {
    Create,
    Update,
    Delete,
    /// Add to the set of this name, or take from it.
    Member {
        field: &'a str,
        remove: bool,
    },
    /// With what the arguments are called, and what the operation calls them.
    Execute(&'a Operation, &'a [(String, String)]),
}

/// What was written.
pub struct Written {
    pub id: String,
    pub revision: Option<i64>,
    /// The tenant the request named.
    tenant: Option<Uuid>,
}

/// The result of an operation that answers with fields.
pub struct Results {
    values: Value,
    tenant: Option<Uuid>,
}

impl Results {
    pub fn field(&self, name: &str, ty: &InputType) -> Option<FieldValue<'static>> {
        result(ty, self.values.get(name)?.clone(), self.tenant)
    }
}

/// What an operation answered with, of type `ty`.
fn result(ty: &InputType, value: Value, tenant: Option<Uuid>) -> Option<FieldValue<'static>> {
    match (ty, value) {
        (_, Value::Null) => None,
        (InputType::Record { .. }, Value::String(id)) => Some(FieldValue::owned_any(Written {
            id,
            revision: None,
            tenant,
        })),
        (_, value) => Gql::from_json(value).ok().map(FieldValue::value),
    }
}

/// `values` with a list where one role was given for a list of one.
fn listed(mut values: Map<String, Value>, of: &[Described]) -> Map<String, Value> {
    for v in of.iter().filter(|v| v.kind == Kind::Roles) {
        if let Some(value) = values.get_mut(&v.name).filter(|v| !v.is_null()) {
            *value = read::listed(value.take());
        }
    }
    values
}

pub async fn write(
    of: &Of<'_>,
    what: Do<'_>,
    ctx: ResolverContext<'_>,
) -> Result<Option<FieldValue<'static>>, Error> {
    let (state, auth) = read::caller(&ctx)?;
    let args = Args::of(&ctx.field())?;
    let (tenant_id, retry_key) = (args.id("tenantId")?, args.text("retryKey")?);
    let model = of.model().to_string();
    // An operation may have an input of this name.
    let expected_revision = match what {
        Do::Execute(..) | Do::Create => None,
        _ => args.long("revision")?,
    };
    let id = || args.needed("id");
    let done = match what {
        Do::Create => {
            let its = of.shape.create.as_deref().unwrap_or_default();
            let values = listed(args.object("input"), its);
            let req = CreateRequest {
                tenant_id,
                model,
                values,
                retry_key,
            };
            app::create(state, auth, req).await
        }
        Do::Update => {
            let mut values = listed(args.object("set"), &of.shape.update);
            for (field, n) in args.object("add") {
                if n.is_null() {
                    continue;
                }
                let twice = format!("`{field}` is set or added to, not both");
                if values.insert(field, json!({ "add": n })).is_some() {
                    return Err(Error::new(twice));
                }
            }
            let req = UpdateRequest {
                tenant_id,
                model,
                id: id()?,
                expected_revision,
                values,
                retry_key,
            };
            app::update(state, auth, req).await
        }
        Do::Delete => {
            let req = DeleteRequest {
                tenant_id,
                model,
                id: id()?,
                expected_revision,
                retry_key,
            };
            app::delete(state, auth, req).await.map(|()| json!({}))
        }
        Do::Member { field, remove } => {
            let req = MemberRequest {
                tenant_id,
                model,
                id: id()?,
                expected_revision,
                field: field.into(),
                member: args.needed("member")?,
                remove,
                retry_key,
            };
            app::members(state, auth, req).await
        }
        Do::Execute(operation, named) => {
            let input: Map<String, Value> = (named.iter())
                .filter_map(|(arg, name)| Some((name.clone(), args.given(arg)?.clone())))
                .collect();
            let req = ExecuteRequest {
                operation: operation.name.clone(),
                tenant_id,
                id: id()?,
                input,
                retry_key,
            };
            let done = app::execute(state, auth, req).await.map_err(gql_error)?;
            let values = done["result"].clone();
            return Ok(match &operation.result {
                Answer::One(ty) => result(ty, values, tenant_id),
                Answer::Fields(_) => Some(FieldValue::owned_any(Results {
                    values,
                    tenant: tenant_id,
                })),
            });
        }
    };
    let done = done.map_err(gql_error)?;
    let id = match done["id"].as_str() {
        Some(id) => id.to_string(),
        // Taken out of a set, or deleted: the request says which it was.
        None => id()?.to_string(),
    };
    Ok(Some(FieldValue::owned_any(Written {
        id,
        revision: done["revision"].as_i64(),
        tenant: tenant_id,
    })))
}

/// The record that was written, as the caller may read it now.
pub async fn record(
    catalog: &Catalog<'_>,
    of: &Of<'_>,
    ctx: ResolverContext<'_>,
) -> Result<Option<FieldValue<'static>>, Error> {
    let (state, auth) = read::caller(&ctx)?;
    let req = {
        let written = ctx.parent_value.try_downcast_ref::<Written>()?;
        let id = Uuid::parse_str(&written.id)?;
        let fields: Vec<SelectionField> = ctx.field().selection_set().collect();
        read::record(catalog, of, fields, id, written.tenant)?
    };
    read::read(&ctx, state, auth, req).await
}

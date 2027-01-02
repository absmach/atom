//! Code of an app that calls other services: its functions and its hooks.
//!
//! An operation runs in one transaction, and may run again. A request to a
//! payment provider fits in neither: it cannot be undone, and SQLite's one
//! writer would wait for it. So a function has no transaction. It reads, calls
//! other services, and writes through operations, each of which commits by
//! itself. It is never run again behind its caller's back.
//!
//! What it reaches is an [`Outer`]: the program that runs Atom decides how a
//! read, an operation and a request to another service are done for its caller.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use atom_core::db::{on_pool, At, Database};
use chrono::Utc;
use proton_core::list::Value;
use proton_core::policy::Target;
use proton_core::schema::{FieldType, Scalar, Scope};
use serde_json::{Map, Value as Json};
use uuid::Uuid;

pub use proton_core::functions::{Hook, Outside};

use crate::operations::{self, Call, Fault, Operation, Operations};
use crate::writes::keys;
pub use crate::writes::keys::Begun;
use crate::{jobs, App, ListError, Who};

type Doing<'a, T> = Pin<Box<dyn Future<Output = Result<T, Fault>> + Send + 'a>>;

/// What the code of a function can do, for whom it runs.
pub trait Outer: Send + Sync {
    /// Read the app's records, or run one of its operations.
    fn ask<'a>(&'a self, method: &'a str, args: Json) -> Doing<'a, Json>;

    /// Send a request to another service.
    fn fetch(&self, request: Request) -> Doing<'_, Response>;
}

/// A request to another service, as the code of a function writes it.
#[derive(Debug, Default)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What the other service answered.
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    /// Names are in lower case, and there once.
    pub headers: Map<String, Json>,
    pub body: Vec<u8>,
}

/// One run of a function or a hook.
#[derive(Clone)]
pub struct Run {
    /// What its code reads of it: `target`, `caller`, `tenant`, `id`, …
    pub about: Json,
    /// The input of a function, or what a hook was sent.
    pub given: Json,
    /// Its own secrets. They are in none of the other parts.
    pub secrets: Arc<Map<String, Json>>,
    pub outer: Arc<dyn Outer>,
}

/// The code of a function or a hook, whatever it is written in.
pub type Code = Box<dyn Fn(Run) -> Doing<'static, Json> + Send + Sync>;

/// What the rules say to a call of a function, with the digest of the call.
pub enum May {
    Call(String),
    /// Not now. What the same call did before may have changed the record: it
    /// gets that answer, if there is one, and is not made.
    Again(String),
    No,
}

/// A call of a function that its caller may send again.
pub struct Named<'a> {
    owner: Uuid,
    key: &'a str,
    request: String,
}

impl<'a> Named<'a> {
    /// The `call` of `caller`, whose digest is `request`. `None` without a
    /// retry key.
    pub fn of(caller: Uuid, call: &Call<'a>, request: String) -> Option<Self> {
        Some(Self {
            owner: keys::owner(caller, call.job),
            key: call.retry_key?,
            request,
        })
    }

    /// The id that the function gives to other services: the same each time.
    pub fn id(&self) -> Uuid {
        let Self {
            owner,
            key,
            request,
        } = self;
        jobs::named(&format!("atom:call:{owner}:{key}:{request}"))
    }

    /// Take the key for this call, before it does anything: who sends it again
    /// meanwhile waits, and another call under the key is refused. One that
    /// began `longest` ago has stopped half way, and may be tried again.
    pub async fn begin(&self, db: &Database, longest: Duration) -> Result<Begun<Json>, ListError> {
        let over = At(Utc::now() - longest);
        keys::take(db, self.owner, self.key, &self.request, over).await
    }

    /// What became of it, if it was made: [`Named::begin`] without making it.
    pub async fn asked(
        &self,
        db: &Database,
        longest: Duration,
    ) -> Result<Option<Begun<Json>>, ListError> {
        let over = At(Utc::now() - longest);
        keys::asked(db, self.owner, self.key, &self.request, over).await
    }

    /// Keep its `answer` for a day. Without one, the key is free again.
    pub async fn end(&self, db: &Database, answer: Option<&Json>) -> Result<(), ListError> {
        let (owner, key) = (self.owner, self.key);
        let Some(answer) = answer else {
            return Ok(keys::free(db, owner, key, &self.request).await?);
        };
        let mut tx = db.begin().await?;
        keys::keep(&mut tx, owner, key, std::slice::from_ref(answer)).await?;
        Ok(tx.commit().await?)
    }
}

impl App {
    /// Whether the rules let `who` make the `call` of the function `of`. To one
    /// asked again they say as little as to an operation: the tenant and the
    /// token have to hold still.
    pub async fn may(
        &self,
        db: &Database,
        who: Who,
        of: &Operation,
        call: &Call<'_>,
    ) -> Result<May, ListError> {
        let mut tx = db.read_snapshot().await?;
        let access = match crate::context(&mut tx, self.schema(), who, call.tenant).await {
            Err(ListError::UnknownCaller | ListError::Inactive) => return Ok(May::No),
            access => access?,
        };
        let target = Target::Custom(of.action.clone());
        let request = operations::digest(call, &access);
        if (self.holds(&mut tx, &access, &of.model, call.target, &target)).await? {
            return Ok(May::Call(request));
        }
        let on = Value::Text(call.target.to_string());
        let again = call.retry_key.is_some()
            && self.admit(&access, &of.model).is_ok()
            && access.covers(&of.model, &target, &on);
        Ok(match again {
            true => May::Again(request),
            false => May::No,
        })
    }

    /// What other services call.
    pub fn hooks(&self) -> &[Hook] {
        &self.hooks
    }

    /// What the functions and hooks may use outside of Atom, by their names.
    pub fn outside(&self) -> impl Iterator<Item = (&str, &Outside)> {
        let functions = (self.operations().iter())
            .filter_map(|of| Some((of.name.as_str(), of.outside.as_ref()?)));
        functions.chain((self.hooks.iter()).map(|of| (of.name.as_str(), &of.outside)))
    }

    /// The tenant of record `id` of `model`, whoever may read it: `None` inside
    /// where it is in none. `None` where there is no such record.
    pub async fn home(
        &self,
        db: &Database,
        model: &str,
        id: Uuid,
    ) -> Result<Option<Option<Uuid>>, sqlx::Error> {
        let Some(model) = self.schema.models.get(model) else {
            return Ok(None);
        };
        let tenant = match &model.scope {
            Scope::TenantRoot => "id".to_string(),
            Scope::Tenant { .. } | Scope::Global => (self.schema.tenant_field(model))
                .and_then(|field| model.fields.get(field))
                .map_or("CAST(NULL AS UUID)".into(), |field| {
                    format!("\"{}\"", field.column)
                }),
        };
        let live = match &model.soft_delete {
            Some(column) => format!(" AND \"{column}\" IS NULL"),
            None => String::new(),
        };
        let sql = format!(
            "SELECT {tenant} FROM \"{}\" WHERE id = $1{live}",
            model.table
        );
        on_pool!(db, |pool| sqlx::query_scalar(&sql)
            .bind(id)
            .fetch_optional(pool)
            .await)
    }

    /// The record of `model` whose `field`, a text, has this `value`, in any
    /// tenant and whoever may read it. Two of them are an error: nobody could
    /// tell which was meant.
    pub async fn find(
        &self,
        db: &Database,
        model: &str,
        field: &str,
        value: &str,
    ) -> Result<Option<Uuid>, Fault> {
        let of = (self.schema.models.get(model))
            .and_then(|model| Some((model, model.fields.get(field)?)))
            .filter(|(_, field)| {
                matches!(
                    &field.ty,
                    FieldType::Scalar {
                        scalar: Scalar::Text
                    }
                )
            });
        let (model, field) =
            of.ok_or_else(|| Fault::broken(format!("{model} has no text `{field}`")))?;
        let live = match &model.soft_delete {
            Some(column) => format!(" AND \"{column}\" IS NULL"),
            None => String::new(),
        };
        let sql = format!(
            "SELECT id FROM \"{}\" WHERE \"{}\" = $1{live} LIMIT 2",
            model.table, field.column
        );
        let found: Vec<Uuid> = on_pool!(db, |pool| sqlx::query_scalar(&sql)
            .bind(value)
            .fetch_all(pool)
            .await)
        .map_err(ListError::from)?;
        match found[..] {
            [] => Ok(None),
            [id] => Ok(Some(id)),
            _ => Err(Fault::broken(format!(
                "several records of {} have that `{}`: mark it @unique",
                model.name, field.name
            ))),
        }
    }
}

impl Operations {
    /// Run `code` for the functions and hooks whose handler is `name`.
    pub fn function(mut self, name: &str, code: Code) -> Self {
        self.functions.insert(name.into(), code);
        self
    }

    /// The secrets that `of` names, and no other.
    pub fn secrets(&self, of: &Outside) -> Arc<Map<String, Json>> {
        let all = (self.secrets.iter()).filter(|(name, _)| of.secrets.contains(name));
        Arc::new(
            all.map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
        )
    }

    /// The settings of the app, which all of its code reads.
    pub fn all_settings(&self) -> Arc<Map<String, Json>> {
        self.settings.clone()
    }

    /// Run what `handler` names.
    pub async fn call(&self, handler: &str, run: Run) -> Result<Json, Fault> {
        match self.functions.get(handler) {
            Some(code) => code(run).await,
            None => Err(Fault::broken(format!("no code for `{handler}`"))),
        }
    }
}

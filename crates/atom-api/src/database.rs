//! The database under the app, for who runs the platform: its tables, and
//! SQL on it. SQL sees every row whatever the app's rules say, Atom's own
//! tables among them, so all of this is off unless `ATOM_SQL_CONSOLE_ENABLED`
//! turns it on, takes a caller with every right of its own, and records each
//! statement.

use std::collections::BTreeSet;

use atom_app::{App, ListError, Who, PLATFORM_MODEL};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    audit::{self, AuditEvent, AuditMeta},
    auth::AuthContext,
    authz::proton::{self, Check},
    db::explore::{self, Naming, Page, Refused, Sight, Table},
    error::AppError,
    models::enums::AuditOutcome,
    operation::audited,
    platform_roles,
    state::AppState,
};

/// The most characters of a statement that its record keeps.
const RECORDED: usize = 4000;
/// The app's action for who may use the console.
const MANAGE: &str = "manage_platform";
/// The platform role of Atom's first administrator.
const ADMIN: &str = "atom-admin";

#[derive(Debug, Serialize)]
pub struct Tables {
    dialect: &'static str,
    items: Vec<TableInfo>,
}

#[derive(Debug, Serialize)]
struct TableInfo {
    #[serde(flatten)]
    table: Table,
    /// Whether the app keeps a model in it, or a model of the app names it.
    app: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    sql: String,
    /// It may change the database.
    #[serde(default)]
    write: bool,
    #[serde(default)]
    offset: usize,
    #[serde(default = "page")]
    limit: usize,
    /// What to call the records that columns of the answer name.
    #[serde(default)]
    names: Vec<Naming>,
    /// See the app's tables as this caller reads them.
    #[serde(default, rename = "as")]
    seen_as: Option<SeenAs>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SeenAs {
    caller: Uuid,
    /// The tenant it works in; none is outside any.
    tenant: Option<Uuid>,
}

fn page() -> usize {
    100
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Answer {
    Page(Page),
    /// It did not run: it changes the database, and was not to.
    Writes {
        writes: bool,
    },
}

fn app() -> Result<&'static App, AppError> {
    atom_app::atom_project()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("Atom's Proton project: {e}")))
}

/// Refuses who does not run the platform. A scoped token never does: SQL
/// knows nothing of its scopes.
async fn admit(state: &AppState, auth: &AuthContext) -> Result<(), AppError> {
    if auth.scoped {
        return Err(AppError::Forbidden);
    }
    // Atom starts an app that says nothing of the platform for development
    // alone: there, its own role for who runs it decides.
    if app()?.target(PLATFORM_MODEL, MANAGE).is_ok() {
        proton::require(state.pool(), auth, Check::platform(auth, MANAGE)).await?;
    } else {
        let held = platform_roles::list(state.pool(), Some(auth.entity_id)).await?;
        if !held.iter().any(|r| r.role == ADMIN) {
            return Err(AppError::Forbidden);
        }
    }
    if !state.config.sql_console_enabled {
        return Err(AppError::not_found(
            "the SQL console is off: ATOM_SQL_CONSOLE_ENABLED=true turns it on",
        ));
    }
    Ok(())
}

/// `GET /database`: the tables with their columns, references and indexes.
pub async fn tables(state: &AppState, auth: &AuthContext) -> Result<Tables, AppError> {
    admit(state, auth).await?;
    let tables = explore::tables(state.pool())
        .await
        .map_err(AppError::Database)?;
    let own = app()?.tables();
    let named: BTreeSet<String> = tables
        .iter()
        .filter(|t| own.contains(t.name.as_str()))
        .flat_map(|t| t.columns.iter().filter_map(|c| c.references.clone()))
        .filter(|t| t != "principals")
        .collect();
    let items = tables.into_iter().map(|table| TableInfo {
        app: own.contains(table.name.as_str()) || named.contains(&table.name),
        table,
    });
    Ok(Tables {
        dialect: state.pool().kind().as_str(),
        items: items.collect(),
    })
}

/// The app's tables as a caller reads them: with all it may do itself, not
/// what a token of its would leave it.
async fn sights(state: &AppState, of: &SeenAs) -> Result<Vec<Sight>, AppError> {
    let who = Who {
        caller: of.caller,
        token: None,
    };
    let sights = app()?.sight(state.pool(), who, of.tenant).await;
    sights.map_err(|e| match e {
        ListError::Database(e) => AppError::Database(e),
        e => AppError::bad_request(e.to_string()),
    })
}

/// `POST /database/query`: run SQL. What would change the database runs only
/// when the request says it may.
pub async fn query(state: &AppState, auth: &AuthContext, q: Query) -> Result<Answer, AppError> {
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "database",
        target_id: None,
        event: "database.query",
    };
    let mut details = json!({
        "sql": q.sql.chars().take(RECORDED).collect::<String>(),
        "write": q.write,
    });
    if let Some(of) = &q.seen_as {
        details["as"] = json!(of);
    }
    let ran = async {
        admit(state, auth).await?;
        let rows = (q.offset, q.limit);
        let sights = match &q.seen_as {
            Some(of) => Some(sights(state, of).await?),
            None => None,
        };
        let (db, sights) = (state.pool(), sights.as_deref());
        match explore::run(db, &q.sql, q.write, rows, &q.names, sights).await {
            Ok(page) => Ok(Some(page)),
            Err(Refused::Writes) => Ok(None),
            Err(Refused::Statement(why)) => Err(AppError::bad_request(why)),
            Err(Refused::Database(e)) => Err(AppError::Database(e)),
        }
    }
    .await;
    let Some(page) = audited(state, meta, details.clone(), ran).await? else {
        return Ok(Answer::Writes { writes: true });
    };
    details["changed"] = Value::from(page.changed);
    let event = AuditEvent {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: Some("database"),
        target_id: None,
        event: "database.query",
        outcome: AuditOutcome::Allow,
        details,
    };
    audit::write(state.pool(), state.config.events.enabled(), event).await;
    Ok(Answer::Page(page))
}

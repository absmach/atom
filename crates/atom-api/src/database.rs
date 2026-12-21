//! The database under the app, for who runs the platform: its tables, and
//! SQL on it. SQL sees every row whatever the app's rules say, Atom's own
//! tables among them, so all of this is off unless `ATOM_SQL_CONSOLE_ENABLED`
//! turns it on, takes a caller with every right of its own, and records each
//! statement.

pub use atom_app::access::{Access, Ask};
use atom_app::{App, ListError, Who, PLATFORM_MODEL};
use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub use crate::db::explore::{Query, Tables};
use crate::{
    audit::{self, AuditEvent, AuditMeta},
    auth::AuthContext,
    authz::proton::{self, Check},
    db::explore::{self, listed, Page, Refused, SeenAs, Sight},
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
    let dialect = atom_app::dialect(state.pool().kind());
    Ok(listed(tables, app()?.schema(), dialect))
}

/// Who `of` names, with all it may do itself, not what a token of its would
/// leave it, and where it works.
fn whom(of: &SeenAs) -> Result<(Who, Option<Uuid>), AppError> {
    let id = |id: &str| {
        Uuid::parse_str(id).map_err(|_| AppError::bad_request(format!("`{id}` is not an id")))
    };
    let who = Who {
        caller: id(&of.caller)?,
        token: None,
    };
    Ok((who, of.tenant.as_deref().map(id).transpose()?))
}

fn refused(e: ListError) -> AppError {
    match e {
        ListError::Database(e) => AppError::Database(e),
        e => AppError::bad_request(e.to_string()),
    }
}

/// The app's tables as a caller reads them.
async fn sights(state: &AppState, of: &SeenAs) -> Result<Vec<Sight>, AppError> {
    let (who, tenant) = whom(of)?;
    let sights = app()?.sight(state.pool(), who, tenant).await;
    sights.map_err(refused)
}

/// `POST /database/access`: what a caller may do with a record, and why.
pub async fn access(state: &AppState, auth: &AuthContext, ask: Ask) -> Result<Access, AppError> {
    let target_id = Uuid::parse_str(&ask.id).ok();
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "record",
        target_id,
        event: "authz.explain",
    };
    let details = json!({ "as": ask.of, "model": ask.model, "id": ask.id });
    let ran = async {
        admit(state, auth).await?;
        let (who, tenant) = whom(&ask.of)?;
        let survey = app()?.survey(state.pool(), who, tenant, &ask.model, &ask.id);
        let survey = survey.await.map_err(refused)?;
        let db = state.pool();
        match explore::run(db, &survey.sql, false, (0, 1), &[], None).await {
            Ok(page) => survey.answer(&page.rows).map_err(AppError::bad_request),
            Err(Refused::Database(e)) => Err(AppError::Database(e)),
            Err(e) => Err(AppError::Internal(anyhow::anyhow!(
                "asking the rules: {e:?}"
            ))),
        }
    }
    .await;
    let access = audited(state, meta, details.clone(), ran).await?;
    let event = AuditEvent {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: Some("record"),
        target_id,
        event: "authz.explain",
        outcome: AuditOutcome::Allow,
        details,
    };
    audit::write(state.pool(), state.config.events.enabled(), event).await;
    Ok(access)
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

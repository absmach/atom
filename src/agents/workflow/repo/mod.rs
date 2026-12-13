//! Private native adapters. Workflow transitions on an existing run or
//! definition execute under its tenant lock (the writer reservation in SQLite).
mod postgres;
mod sqlite;

use super::super::contract::Scope;
use super::records::{ActionRow, DefinitionRow, RunRow, BATCH, HISTORY_LIMIT};
use crate::db::{ConnectionRef, DbExecutor};
use crate::error::{db_err, AppError};
use uuid::Uuid;

pub(super) enum ActionSelection {
    Approved,
    Expired,
    Uncertain,
}

macro_rules! adapter {
    ($name:ident($($param:ident: $ty:ty),*) -> $ret:ty) => {
        pub(super) async fn $name(executor: &mut impl DbExecutor, $($param: $ty),*) -> Result<$ret, AppError> {
            match executor.connection() {
                ConnectionRef::Postgres(conn) => postgres::$name(conn, $($param),*).await,
                ConnectionRef::Sqlite(conn) => sqlite::$name(conn, $($param),*).await,
            }
        }
    };
}

adapter!(lock_tenant(tenant_id: Uuid) -> bool);
adapter!(mailbox(scope: &Scope) -> Option<String>);
adapter!(definition(id: Uuid) -> Option<DefinitionRow>);
adapter!(definitions(scope: &Scope) -> Vec<DefinitionRow>);
adapter!(due_definitions(now: i64) -> Vec<DefinitionRow>);
adapter!(insert_definition(row: &DefinitionRow) -> ());
adapter!(update_definition(row: &DefinitionRow) -> ());
adapter!(revoke_version(agent_id: Uuid, version: i64, now: i64) -> ());
adapter!(run(id: Uuid) -> Option<RunRow>);
adapter!(runs(definition: &DefinitionRow) -> Vec<RunRow>);
adapter!(insert_run(row: &RunRow, occurrence: Option<&str>) -> bool);
adapter!(update_run(row: &RunRow) -> ());
adapter!(claim_candidates(now: i64) -> Vec<RunRow>);
adapter!(tenant_running(tenant_id: Uuid) -> bool);
adapter!(recoverable(now: i64) -> Vec<RunRow>);
adapter!(privacy_due(now: i64) -> Vec<RunRow>);
adapter!(queue(now: i64) -> (i64, Option<i64>));
adapter!(add_attempt(row: &RunRow, now: i64) -> ());
adapter!(finish_attempt(row: &RunRow, status: &str) -> ());
adapter!(action(run_id: Uuid) -> Option<ActionRow>);
adapter!(insert_action(row: &ActionRow) -> ());
adapter!(update_action(row: &ActionRow) -> ());
adapter!(action_candidates(selection: ActionSelection, at: i64) -> Vec<ActionRow>);

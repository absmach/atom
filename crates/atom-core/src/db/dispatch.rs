//! One call for both databases.
//!
//! Each macro takes where to run and one of three things:
//!
//! - `on_tx!(tx, |conn| sqlx::query("...").execute(conn).await)`: a query that
//!   PostgreSQL and SQLite both understand, written once. Parameters are `$1`,
//!   `$2`, which SQLx binds by number on either.
//! - `on_tx!(tx, |conn, locking| ...)`: the same for a query that locks the rows
//!   it reads. `locking("FOR UPDATE")` is that clause on PostgreSQL and nothing
//!   on SQLite, whose write transactions run one at a time.
//! - `on_tx!(tx, grants_of(id))`: `postgres::grants_of(conn, id)` or
//!   `sqlite::grants_of(conn, id)`, the caller's own modules, where the two
//!   need SQL of their own.
//!
//! The compiler writes the query out for each driver. Nothing is translated
//! or chosen by text while Atom runs.

/// Run on a [`Database`](super::Database)'s pool.
#[macro_export]
macro_rules! on_pool {
    ($db:expr, |$conn:ident| $query:expr) => {
        match $db {
            $crate::db::Database::Postgres($conn) => $query,
            $crate::db::Database::Sqlite(db) => {
                let $conn = &db.pool;
                $query
            }
        }
    };
    ($db:expr, $call:ident($($arg:expr),* $(,)?)) => {
        match $db {
            $crate::db::Database::Postgres(pool) => postgres::$call(pool, $($arg),*).await,
            $crate::db::Database::Sqlite(db) => sqlite::$call(&db.pool, $($arg),*).await,
        }
    };
}

/// Run on an open [`DbTransaction`](super::DbTransaction)'s connection.
#[macro_export]
macro_rules! on_tx {
    ($tx:expr, |$conn:ident| $query:expr) => {
        match $tx {
            $crate::db::DbTransaction::Postgres(tx) => {
                let $conn: &mut sqlx::PgConnection = tx;
                $query
            }
            $crate::db::DbTransaction::Sqlite(tx, _) => {
                let $conn: &mut sqlx::SqliteConnection = tx;
                $query
            }
        }
    };
    ($tx:expr, |$conn:ident, $locking:ident| $query:expr) => {
        match $tx {
            $crate::db::DbTransaction::Postgres(tx) => {
                let $conn: &mut sqlx::PgConnection = tx;
                let $locking = |clause: &'static str| clause;
                $query
            }
            $crate::db::DbTransaction::Sqlite(tx, _) => {
                let $conn: &mut sqlx::SqliteConnection = tx;
                let $locking = |_: &'static str| "";
                $query
            }
        }
    };
    ($tx:expr, $call:ident($($arg:expr),* $(,)?)) => {
        match $tx {
            $crate::db::DbTransaction::Postgres(tx) => postgres::$call(tx, $($arg),*).await,
            $crate::db::DbTransaction::Sqlite(tx, _) => sqlite::$call(tx, $($arg),*).await,
        }
    };
}

/// Run on either: anything that is [`IntoTarget`](super::IntoTarget).
#[macro_export]
macro_rules! on_db {
    ($db:expr, |$conn:ident| $query:expr) => {
        match $crate::db::IntoTarget::into_target($db) {
            $crate::db::Target::PoolPostgres($conn) => $query,
            $crate::db::Target::ConnectionPostgres($conn) => $query,
            $crate::db::Target::PoolSqlite($conn) => $query,
            $crate::db::Target::ConnectionSqlite($conn) => $query,
        }
    };
    ($db:expr, $call:ident($($arg:expr),* $(,)?)) => {
        match $crate::db::IntoTarget::into_target($db) {
            $crate::db::Target::PoolPostgres(db) => postgres::$call(db, $($arg),*).await,
            $crate::db::Target::ConnectionPostgres(db) => postgres::$call(db, $($arg),*).await,
            $crate::db::Target::PoolSqlite(db) => sqlite::$call(db, $($arg),*).await,
            $crate::db::Target::ConnectionSqlite(db) => sqlite::$call(db, $($arg),*).await,
        }
    };
}

pub use {on_db, on_pool, on_tx};

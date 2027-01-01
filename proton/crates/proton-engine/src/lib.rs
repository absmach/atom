//! What Proton does with a project, for every program that shows it: the
//! checks and proofs, the MCP server, the SQLite and Postgres sandboxes, the
//! database with its migrations and seeds, the app's run and its gateways, the
//! canvas, and in [`studio`] what Studio does on top of them. The command
//! line, `proton-server` and Studio's window are programs over it.

/// The name of the command line, whose crate is `atom-cli`: messages take it
/// from here.
pub const CLI: &str = "atom";

pub mod agent;
pub mod calls;
pub mod catalog;
pub mod checks;
pub mod clients;
pub mod cloud;
pub mod coverage;
pub mod db;
pub mod deploy;
pub mod docker_pg;
pub mod draft;
pub mod drift;
pub mod equivalence;
pub mod explain;
pub mod explore;
pub mod fuzz;
pub mod generate;
pub mod indexes;
pub mod keep;
pub mod kept;
pub mod mcp;
pub mod memory;
pub mod migrations;
pub mod more;
pub mod new;
pub mod on_database;
pub mod operations;
pub mod pg;
pub mod release;
pub mod report;
pub mod reset;
pub mod review;
pub mod run;
pub mod sandbox;
pub mod seeds;
pub mod shared;
pub mod sql_proof;
pub mod sql_read;
pub mod stack;
pub mod studio;
pub mod typecheck;
pub mod ui;
pub mod update;
pub mod waiting;
pub mod writes;

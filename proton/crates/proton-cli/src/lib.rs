//! The `proton` command line, the MCP server and the SQLite and Postgres
//! sandboxes.

pub mod agent;
pub mod catalog;
pub mod checks;
pub mod db;
pub mod docker_pg;
pub mod draft;
pub mod drift;
pub mod equivalence;
pub mod explain;
pub mod explore;
pub mod fuzz;
pub mod generate;
pub mod indexes;
pub mod mcp;
pub mod migrations;
pub mod more;
pub mod pg;
pub mod report;
pub mod reset;
pub mod run;
pub mod sandbox;
pub mod seeds;
pub mod shared;
pub mod ui;

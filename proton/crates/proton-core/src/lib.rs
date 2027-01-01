//! Proton core: schema compiler, Cedar access rules, the policy IR and its backends
//! (evaluator, SQL, SMT), plus the verification built on them.

pub mod access;
pub mod advise;
pub mod api;
pub mod atom;
pub mod calls;
pub mod cases;
pub mod cedar;
mod cedar_src;
pub mod clock;
pub mod condition;
pub mod contract;
pub mod diag;
pub mod eval;
pub mod explore;
pub mod functions;
pub mod jobs;
pub mod list;
pub mod materialize;
pub mod migrate;
pub mod operations;
pub mod overlap;
pub mod policy;
pub mod project;
pub mod rls;
pub mod row_check;
pub mod schema;
pub mod screens;
pub mod settings;
pub mod smt;
pub mod sql;
pub mod verify;
pub mod write;

pub use diag::Diagnostic;
pub use schema::{compile, compile_for, Compiled, Runtime, Schema, Source};

//! Neutron core: schema compiler, Cedar access rules, the policy IR and its backends
//! (evaluator, SQL, SMT), plus the verification built on them.

pub mod advise;
pub mod cases;
pub mod cedar;
pub mod contract;
mod cedar_src;
pub mod diag;
pub mod eval;
pub mod list;
pub mod materialize;
pub mod migrate;
pub mod policy;
pub mod rls;
pub mod project;
pub mod schema;
pub mod smt;
pub mod sql;
pub mod verify;
pub mod write;

pub use diag::Diagnostic;
pub use schema::{compile, compile_for, Compiled, Runtime, Schema, Source};

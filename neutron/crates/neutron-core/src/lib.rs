//! Neutron core: schema compiler, access policy IR and its three backends
//! (evaluator, SQL, SMT), plus the verification built on them.

pub mod cases;
pub mod cel;
pub mod diag;
pub mod eval;
pub mod policy;
pub mod project;
pub mod schema;
pub mod smt;
pub mod sql;
pub mod verify;

pub use diag::Diagnostic;
pub use schema::{compile, Compiled, Schema, Source};

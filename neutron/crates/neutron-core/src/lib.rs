//! Neutron core: schema compiler, access policy IR and its three backends
//! (evaluator, SQL, SMT), plus the verification built on them.

pub mod diag;
pub mod schema;

pub use diag::Diagnostic;
pub use schema::{compile, Compiled, Schema, Source};

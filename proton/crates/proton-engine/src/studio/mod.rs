//! What Atom Studio does, without the pages that show it: the project on
//! disk, the checks on it, its database, migrations and seeds, the agents, and
//! what to do next. Nothing here draws or knows of a UI toolkit, and what
//! takes long is a plain function to call on a thread of the caller's.

pub mod agent;
pub mod answers;
pub mod asks;
pub mod brief;
pub use crate::checks;
pub mod data;
pub mod database;
pub mod drift;
pub mod guide;
pub mod layout;
pub mod model;
pub mod next;
pub mod operations;
pub mod outside;
pub mod project;
pub mod ready;
pub mod recent;
pub mod run;
pub mod samples;
pub mod schema_edit;
pub mod spec;
pub mod tasks;
pub mod why;
pub mod wizard;

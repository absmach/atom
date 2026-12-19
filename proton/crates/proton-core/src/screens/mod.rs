//! The screens of an app's UI: suggested from the models and from who may do
//! what, kept in `ui/screens.toml`, and checked against the rules. They say
//! what each screen shows and offers to whom, not how it is built.

mod rules;

pub use rules::{Access, Rules};

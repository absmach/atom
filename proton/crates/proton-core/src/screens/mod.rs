//! The screens of an app's UI: suggested from the models and from who may do
//! what, kept in `ui/screens.toml`, and checked against the rules. They say
//! what each screen shows and offers to whom, not how it is built.

mod check;
mod rules;
mod suggest;

pub use check::{check, Finding, Level};
pub use rules::{Access, Rules};
pub use suggest::suggest;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Where a project keeps its screens.
pub const FILE: &str = "ui/screens.toml";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    List,
    Detail,
    Create,
    Edit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Screen {
    pub id: String,
    pub title: String,
    pub kind: Kind,
    pub model: String,
    /// Who opens it.
    pub roles: Vec<String>,
    #[serde(default)]
    pub fields: Vec<String>,
    /// Fields that only some of the roles see or change.
    #[serde(default)]
    pub only: IndexMap<String, Vec<String>>,
    /// `create`, `update`, `delete` or an action of the app's own, with the roles each is offered to.
    #[serde(default)]
    pub actions: IndexMap<String, Vec<String>>,
    /// Fields the form sets without asking: `caller`, `now`, or a value.
    #[serde(default)]
    pub preset: IndexMap<String, String>,
    /// Models listed on this record's page.
    #[serde(default)]
    pub parts: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Screens {
    #[serde(default, rename = "screen")]
    pub screens: Vec<Screen>,
}

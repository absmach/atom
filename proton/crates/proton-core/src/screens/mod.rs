//! The screens of an app's UI: suggested from the models and from who may do
//! what, kept in `ui/screens.toml`, and checked against the rules. They say
//! what each screen shows and offers to whom, not how it is built.

mod check;
mod edit;
mod rules;
mod suggest;

pub use check::{check, fix_all, Finding, Fix, Level};
pub use edit::{choices, needs, Choices};
pub use rules::{Access, Rules, MANAGE_ACCESS, MEMBER};
pub use suggest::{forms, suggest};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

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
    /// What it offers, with the roles each is offered to: `create`, `update`,
    /// `delete`, an action of the app's own, `search` on a list, and on a
    /// record's page `share` and the sets it can be added to (`members`).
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

impl Screens {
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// The file, written for a person to read and change.
    pub fn to_toml(&self) -> String {
        let mut out = String::from(
            "# The app's screens: who opens each, what it shows and what it offers.\n\
             # Change them as you like; `proton ui check` compares them with the\n\
             # access rules.\n",
        );
        for s in &self.screens {
            let _ = write!(
                out,
                "\n[[screen]]\nid = {}\ntitle = {}\nkind = {}\nmodel = {}\nroles = {}\n",
                quote(&s.id),
                quote(&s.title),
                quote(s.kind.as_str()),
                quote(&s.model),
                list(&s.roles),
            );
            let mut line = |key: &str, value: String, empty: bool| {
                if !empty {
                    let _ = writeln!(out, "{key} = {value}");
                }
            };
            line("fields", list(&s.fields), s.fields.is_empty());
            line("only", table(&s.only, |v| list(v)), s.only.is_empty());
            line(
                "actions",
                table(&s.actions, |v| list(v)),
                s.actions.is_empty(),
            );
            line(
                "preset",
                table(&s.preset, |v| quote(v)),
                s.preset.is_empty(),
            );
            line("parts", list(&s.parts), s.parts.is_empty());
        }
        out
    }
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::List => "list",
            Kind::Detail => "detail",
            Kind::Create => "create",
            Kind::Edit => "edit",
        }
    }
}

fn quote(s: &str) -> String {
    toml::Value::from(s).to_string()
}

fn list(items: &[String]) -> String {
    let items: Vec<String> = items.iter().map(|i| quote(i)).collect();
    format!("[{}]", items.join(", "))
}

fn table<V>(map: &IndexMap<String, V>, value: impl Fn(&V) -> String) -> String {
    let pairs: Vec<String> = map
        .iter()
        .map(|(k, v)| format!("{} = {}", quote(k), value(v)))
        .collect();
    format!("{{ {} }}", pairs.join(", "))
}

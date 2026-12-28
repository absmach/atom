//! The screens of the app's UI on one board, as one person sees them: who
//! that is, and where each screen is for them.

use super::pages::{self, Page};
use super::test::api::{self, Api, Visitor};
use super::test::visits::visitors;
use crate::run::database;
use anyhow::{Context as _, Result};
use proton_core::project;
use proton_core::screens::{Kind, Rules, Screen};
use serde::Serialize;
use std::path::Path;

/// Whose eyes the board has.
#[derive(Debug, Clone)]
pub enum As {
    /// The seeded person with the role who has most records to show.
    Role(String),
    /// Who signs in with this.
    Person(String),
}

/// Where a screen is for someone, or why it is nowhere.
type Found = std::result::Result<String, String>;

#[derive(Debug, Serialize)]
pub struct Board {
    pub person: Option<Visitor>,
    /// Every screen of the app: those the person cannot open say why.
    pub screens: Vec<Tile>,
}

#[derive(Debug, Serialize)]
pub struct Tile {
    pub id: String,
    pub title: String,
    /// Where it is, for this person; none when it cannot be opened.
    pub path: Option<String>,
    /// Why not.
    pub why: Option<String>,
}

fn tile(id: &str, title: &str, found: Found) -> Tile {
    let (path, why) = match found {
        Ok(path) => (Some(path), None),
        Err(why) => (None, Some(why)),
    };
    Tile {
        id: id.into(),
        title: title.into(),
        path,
        why,
    }
}

/// Every screen of the app, as `who` sees it. `url` is the run's gateway,
/// which asks Atom for the records.
pub fn board(dir: &Path, url: &str, who: &As) -> Result<Board> {
    let plan = super::screens(dir)?;
    let p = project::load(dir)?;
    let schema = p.schema.as_ref().context("the project does not compile")?;
    let matrix = super::plan::matrix(schema);
    let rules = Rules::new(schema, &matrix);
    let people = database::people(&mut crate::reset::connect(dir, p.database)?)?;
    let all = visitors(&people, schema, &rules);
    let with = all.into_iter().filter(|v| match who {
        As::Role(role) => v.roles.contains(role),
        As::Person(person) => v.identifier == *person,
    });
    // Whoever has the most screens with something on them.
    let mut best: Option<(usize, Visitor, Vec<Found>)> = None;
    for v in with.take(4) {
        let api = Api::sign_in(url, &v)?;
        let found: Vec<Found> = plan.screens.iter().map(|s| find(s, &v, &api)).collect();
        let opened = found.iter().filter(|f| f.is_ok()).count();
        if best.as_ref().is_none_or(|b| opened > b.0) {
            best = Some((opened, v, found));
        }
    }
    let (person, found) = match best {
        Some((_, v, found)) => (Some(v), found),
        None => {
            let why = match who {
                As::Role(role) => format!("no one in the database has the role {role}"),
                As::Person(person) => format!("no one in the database signs in as {person}"),
            };
            (None, vec![Err(why); plan.screens.len()])
        }
    };
    let more = pages::besides(dir, &plan);
    let mut screens: Vec<Tile> = (plan.screens.iter().zip(found))
        .map(|(s, found)| tile(&s.id, &s.title, found))
        .chain(more.iter().map(|page| {
            let found = match &person {
                Some(v) => open(page, v),
                None => Err("no one is signed in to open it".into()),
            };
            tile(&page.id, &page.title, found)
        }))
        .collect();
    // What the person cannot open comes last.
    screens.sort_by_key(|t| t.path.is_none());
    Ok(Board { person, screens })
}

/// Where a planned screen is for `v`.
fn find(s: &Screen, v: &Visitor, api: &Api) -> Found {
    if !s.roles.iter().any(|r| v.roles.contains(r)) {
        return Err(format!("for {}, not {}", s.roles.join(" or "), v.name));
    }
    // One the person may not list has none to show.
    let records = api.records(&s.model).map_err(|e| format!("{e:#}"))?;
    let record = match s.kind {
        Kind::List | Kind::Create => return Ok(api::path(s, None, v)),
        Kind::Detail => records.first(),
        Kind::Edit => records
            .iter()
            .find(|r| api.may(&s.model, r, "update").unwrap_or(false)),
    };
    match record.and_then(api::id) {
        Some(id) => Ok(api::path(s, Some(&id), v)),
        None => Err(format!("{} has no {} to open here", v.name, s.model)),
    }
}

/// Where a page is that only the code knows.
fn open(page: &Page, v: &Visitor) -> Found {
    if page.takes {
        return Err(format!(
            "{} needs a record: plan it in ui/screens.toml to see it here",
            page.path
        ));
    }
    Ok(api::in_tenant(page.path.clone(), v))
}

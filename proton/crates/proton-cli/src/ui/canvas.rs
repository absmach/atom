//! The screens of the app's UI on one board, as one person sees them: who
//! that is for a role, and where each screen is for them.

use super::test::api::{self, Api};
use super::test::visits::visitors;
use crate::run::database;
use anyhow::{Context as _, Result};
use proton_core::project;
use proton_core::screens::{Kind, Rules};
use serde::Serialize;
use std::path::Path;

/// Where a screen is for someone, or why it is nowhere.
type Found = (Option<String>, Option<String>);

#[derive(Debug, Serialize)]
pub struct Board {
    /// Who is signed in for it, and their name.
    pub person: Option<(String, String)>,
    pub screens: Vec<Tile>,
}

#[derive(Debug, Serialize)]
pub struct Tile {
    pub id: String,
    pub title: String,
    pub kind: Kind,
    /// Where it is, for this person; none when it cannot be opened.
    pub path: Option<String>,
    /// Why not.
    pub why: Option<String>,
}

/// The screens `role` opens, as the seeded person with the role who has most
/// records to show. `api` is the run's gateway, which asks Atom for them.
pub fn board(dir: &Path, api: &str, role: &str) -> Result<Board> {
    let url = api;
    let plan = super::screens(dir)?;
    let p = project::load(dir)?;
    let schema = p.schema.as_ref().context("the project does not compile")?;
    let matrix = super::plan::matrix(schema);
    let rules = Rules::new(schema, &matrix);
    let people = database::people(&mut crate::reset::connect(dir, p.database)?)?;
    let all = visitors(&people, schema, &rules);
    let with: Vec<_> = all
        .iter()
        .filter(|v| v.roles.iter().any(|r| r == role))
        .collect();
    let mut screens: Vec<Tile> = plan
        .screens
        .iter()
        .filter(|s| s.roles.iter().any(|r| r == role))
        .map(|s| Tile {
            id: s.id.clone(),
            title: s.title.clone(),
            kind: s.kind,
            path: None,
            why: Some(format!("no one in the database has the role {role}")),
        })
        .collect();
    // Whoever has the most screens with something on them.
    let mut best: Option<(usize, &api::Visitor, Vec<Found>)> = None;
    for v in with.iter().take(4) {
        let api = Api::sign_in(url, v)?;
        let mut found = Vec::new();
        for s in plan
            .screens
            .iter()
            .filter(|s| s.roles.iter().any(|r| r == role))
        {
            // One the person may not list has none to show.
            let records = match api.records(&s.model) {
                Ok(r) => r,
                Err(e) => {
                    found.push((None, Some(format!("{e:#}"))));
                    continue;
                }
            };
            let record = match s.kind {
                Kind::Detail => records.first().cloned(),
                Kind::Edit => {
                    let mut may = None;
                    for r in &records {
                        if api.may(&s.model, r, "update").unwrap_or(false) {
                            may = Some(r.clone());
                            break;
                        }
                    }
                    may
                }
                Kind::List | Kind::Create => None,
            };
            let needs = matches!(s.kind, Kind::Detail | Kind::Edit);
            found.push(match (needs, record.as_ref().and_then(api::id)) {
                (true, None) => (
                    None,
                    Some(format!("{} has no {} to open here", v.name, s.model)),
                ),
                (_, id) => (Some(api::path(s, id.as_deref(), v)), None),
            });
        }
        let opened = found.iter().filter(|f| f.0.is_some()).count();
        if best.as_ref().is_none_or(|b| opened > b.0) {
            best = Some((opened, v, found));
        }
    }
    let Some((_, v, found)) = best else {
        return Ok(Board {
            person: None,
            screens,
        });
    };
    for (tile, (path, why)) in screens.iter_mut().zip(found) {
        tile.path = path;
        tile.why = why;
    }
    Ok(Board {
        person: Some((v.identifier.clone(), v.name.clone())),
        screens,
    })
}

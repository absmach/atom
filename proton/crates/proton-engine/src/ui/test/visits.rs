//! Each screen, opened by someone of each role and by someone it is not for.

use super::api::{id, path, Api, Visitor};
use super::page::{Page, Seen, LOOK};
use super::{Visit, SIGN_IN};
use crate::run::database::Person;
use crate::run::gateway;
use crate::ui::browser::Browser;
use crate::ui::tab::Tab;
use anyhow::Result;
use proton_core::schema::Schema;
use proton_core::screens::{Kind, Rules, Screen, Screens, MEMBER};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const WAIT: Duration = Duration::from_secs(20);

/// Everyone who can sign in, in each of their tenants; whoever has fewest
/// roles first, who shows best what a role does.
pub fn visitors(people: &[Person], schema: &Schema, rules: &Rules) -> Vec<Visitor> {
    let mut all = Vec::new();
    for p in people {
        let someone = |tenant: Option<String>, mut roles: Vec<String>| {
            // Everyone is a member, whatever else they are.
            if rules.has_member() && !roles.iter().any(|r| r == MEMBER) {
                roles.insert(0, MEMBER.into());
            }
            Visitor {
                identifier: p.identifier.clone(),
                name: p.name.clone(),
                tenant,
                roles,
            }
        };
        for t in &p.tenants {
            all.push(someone(Some(t.id.clone()), t.roles.clone()));
        }
        if schema.tenant.is_none() {
            all.push(someone(None, Vec::new()));
        }
    }
    all.sort_by_key(|v| v.roles.len());
    all
}

/// What every screen is checked with.
pub struct With<'a> {
    pub rules: Rules<'a>,
    pub plan: &'a Screens,
    pub visitors: Vec<Visitor>,
    pub phone: bool,
    pub folder: PathBuf,
    pub url: String,
    pub signed: Signed,
    pub say: &'a (dyn Fn(String) + Sync),
}

/// Who signed in to Atom so far: once each, for all of the screens.
#[derive(Default)]
pub struct Signed(Mutex<BTreeMap<Who, Arc<Api>>>);
/// As whom, and in which tenant.
type Who = (String, Option<String>);

impl Signed {
    fn api(&self, url: &str, v: &Visitor) -> Result<Arc<Api>> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let who = (v.identifier.clone(), v.tenant.clone());
        if let Some(api) = all.get(&who) {
            return Ok(api.clone());
        }
        let api = Arc::new(Api::sign_in(url, v)?);
        all.insert(who, api.clone());
        Ok(api)
    }
}

/// One screen after another, in a browser of its own.
pub struct Check<'a> {
    pub with: &'a With<'a>,
    pub browser: Browser,
}

pub const DESKTOP: [u32; 2] = [1280, 800];
pub const PHONE: [u32; 2] = [390, 844];

impl Check<'_> {
    pub fn screen(&mut self, s: &Screen) -> Result<Vec<Visit>> {
        let visitors = &self.with.visitors;
        let mut out: Vec<Visit> = Vec::new();
        let mut known = None;
        for role in &s.roles {
            let mut visit = Visit {
                screen: s.id.clone(),
                role: role.clone(),
                ..Visit::default()
            };
            let with: Vec<&Visitor> = visitors.iter().filter(|v| v.roles.contains(role)).collect();
            if with.is_empty() {
                visit
                    .notes
                    .push(format!("no one in the database has the role {role}"));
                out.push(visit);
                continue;
            }
            // Someone who has a record to open, where one is needed.
            let mut found = None;
            for v in with {
                let api = self.with.signed.api(&self.with.url, v)?;
                let (records, record) = api.opens(s)?;
                // A list shows best with records; the others need one.
                let some = match s.kind {
                    Kind::List => !records.is_empty(),
                    Kind::Create => true,
                    Kind::Detail | Kind::Edit => record.is_some(),
                };
                if found.is_none() || some {
                    found = Some((v, api, record, records, some));
                }
                if some {
                    break;
                }
            }
            let Some((v, api, record, records, some)) = found else {
                continue;
            };
            visit.person = v.name.clone();
            if !some && matches!(s.kind, Kind::Detail | Kind::Edit) {
                visit.notes.push(format!(
                    "the seeds have no {} a {role} could open here",
                    s.model
                ));
                out.push(visit);
                continue;
            }
            known = known.or(record.as_ref().and_then(id));
            self.visit(s, v, &api, record.as_ref(), &records, &mut visit)?;
            out.push(visit);
        }
        // And someone it is not for.
        let other = visitors
            .iter()
            .find(|v| !v.roles.is_empty() && !v.roles.iter().any(|r| s.roles.contains(r)));
        let needs = matches!(s.kind, Kind::Detail | Kind::Edit);
        if let Some(v) = other.filter(|_| known.is_some() || !needs) {
            let mut visit = Visit {
                screen: s.id.clone(),
                role: v.roles.join(", "),
                person: v.name.clone(),
                path: path(s, known.as_deref(), v),
                ..Visit::default()
            };
            (self.with.say)(format!("{} as {} ({})", s.id, v.name, visit.role));
            let mut tab = self.browser.tab()?;
            self.browser.size(&tab, DESKTOP, false)?;
            let go = gateway::sign_in_url(&self.with.url, &v.identifier, &visit.path);
            self.browser.open(&mut tab, &go)?;
            match self.look(&mut tab)? {
                None => visit.problems.push(format!(
                    "this screen is not for {}: the page should say so, with data-screen=\"none\", but has no data-screen",
                    visit.role
                )),
                Some(p) if p.screen == s.id => visit.problems.push(format!(
                    "opens for {}, whom the plan does not name",
                    visit.role
                )),
                Some(p) if p.screen == SIGN_IN => visit.problems.push(format!(
                    "asks {} to sign in, who is signed in: say that the screen is not for them",
                    v.name
                )),
                Some(_) => {}
            }
            self.keep(&tab, &mut visit)?;
            self.browser.close(tab);
            out.push(visit);
        }
        Ok(out)
    }

    /// Open the screen as `v` and compare.
    pub fn visit(
        &mut self,
        s: &Screen,
        v: &Visitor,
        api: &Api,
        record: Option<&Value>,
        records: &[Value],
        visit: &mut Visit,
    ) -> Result<()> {
        visit.path = path(s, record.and_then(id).as_deref(), v);
        (self.with.say)(format!("{} as {} ({})", s.id, v.name, visit.role));
        let mut tab = self.browser.tab()?;
        let phone = self.with.phone;
        let (first, second) = if phone {
            (PHONE, DESKTOP)
        } else {
            (DESKTOP, PHONE)
        };
        self.browser.size(&tab, first, phone)?;
        let go = gateway::sign_in_url(&self.with.url, &v.identifier, &visit.path);
        self.browser.open(&mut tab, &go)?;
        let page = self.look(&mut tab)?;
        self.keep(&tab, visit)?;
        let Some(page) = page.filter(|p| p.screen == s.id) else {
            visit.problems.push(format!(
                "does not open for {}: no element with data-screen=\"{}\" was seen in {} seconds",
                visit.role,
                s.id,
                WAIT.as_secs()
            ));
            visit.problems.append(&mut tab.wrong);
            self.browser.close(tab);
            return Ok(());
        };
        self.browser.size(&tab, second, !phone)?;
        let other = self.look(&mut tab)?.unwrap_or_default();
        let how = if phone { "desktop" } else { "phone" };
        for (wide, what) in [(page.wide, "window"), (other.wide, how)] {
            if wide {
                visit
                    .problems
                    .push(format!("is wider than the {what}: it scrolls sideways"));
            }
        }
        let seen = Seen {
            rules: &self.with.rules,
            screen: s,
            by: v,
            api,
            record,
            records,
        };
        seen.compare(&page, visit)?;
        visit.problems.append(&mut tab.wrong);
        self.browser.close(tab);
        Ok(())
    }

    pub fn look(&mut self, tab: &mut Tab) -> Result<Option<Page>> {
        let seen = self.browser.until(tab, LOOK, WAIT)?;
        Ok(serde_json::from_value(seen)?)
    }

    pub fn keep(&mut self, tab: &Tab, visit: &mut Visit) -> Result<()> {
        let safe = |s: &str| s.replace(|c: char| !c.is_alphanumeric() && c != '-', "_");
        let name = format!("{}.{}.png", safe(&visit.screen), safe(&visit.role));
        let file = self.with.folder.join(name);
        self.browser.picture(tab, &file)?;
        visit.picture = Some(file);
        Ok(())
    }
}

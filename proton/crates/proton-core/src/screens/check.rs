//! The screens against the models and the rules: a screen nobody it names may
//! open, a button Atom would refuse, a form that cannot be sent, and what the
//! rules allow that no screen is for.

use super::edit::needs;
use super::rules::{required, searchable, shown, Access, Rules};
use super::{Kind, Screen, Screens};
use crate::schema::{Field, FieldType, Model, Scalar};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// The screen cannot work as written.
    Problem,
    /// Worth a look; the screen works.
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub level: Level,
    pub screen: Option<String>,
    pub message: String,
}

pub fn check(screens: &Screens, rules: &Rules) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut ids = BTreeSet::new();
    for s in &screens.screens {
        let mut c = Check {
            s,
            rules,
            out: &mut out,
        };
        if !ids.insert(&s.id) {
            c.problem("another screen has this id".into());
        }
        match rules.schema.model(&s.model) {
            Some(m) => c.screen(m),
            None => c.problem(format!("there is no model {}", s.model)),
        }
    }
    unoffered(screens, rules, &mut out);
    out
}

struct Check<'a> {
    s: &'a Screen,
    rules: &'a Rules<'a>,
    out: &'a mut Vec<Finding>,
}

impl Check<'_> {
    fn say(&mut self, level: Level, message: String) {
        let screen = Some(self.s.id.clone());
        self.out.push(Finding {
            level,
            screen,
            message,
        });
    }

    fn problem(&mut self, message: String) {
        self.say(Level::Problem, message);
    }

    /// Whether `role` may do `what`, saying so when it may not.
    fn may(&mut self, access: &Access, role: &str, what: &str) {
        match access {
            Access::No => self.problem(format!("{role} may never {what}")),
            Access::Unknown => self.say(
                Level::Note,
                format!("the solver could not tell whether {role} may {what}"),
            ),
            Access::Yes | Access::When(_) => {}
        }
    }

    /// The roles that exist, of those the screen names in one place.
    fn known(&mut self, roles: &[String], opens: bool) -> Vec<String> {
        let mut known = Vec::new();
        for r in roles {
            if !self.rules.roles.contains(&r.as_str()) {
                self.problem(format!("there is no role {r}"));
            } else if !opens && !self.s.roles.contains(r) {
                self.problem(format!("{r} is named here but does not open the screen"));
            } else {
                known.push(r.clone());
            }
        }
        known
    }

    fn screen(&mut self, m: &Model) {
        let (s, rules) = (self.s, self.rules);
        if s.roles.is_empty() {
            self.problem("nobody opens it: name its roles".into());
        }
        let action = needs(s.kind);
        let opens: Vec<String> = self
            .known(&s.roles, true)
            .into_iter()
            .filter(|r| {
                let access = rules.access(&m.name, action, r);
                self.may(access, r, &format!("{action} {}", m.name));
                *access != Access::No
            })
            .collect();
        for f in &s.fields {
            let Some(field) = m.fields.get(f) else {
                self.problem(format!("{} has no field {f}", m.name));
                continue;
            };
            if matches!(field.ty, FieldType::Roles) {
                self.problem(format!("{f} holds roles, which are set on memberships"));
            }
            // A create rule covers the whole record.
            if s.kind == Kind::Create {
                continue;
            }
            let who = match s.only.get(f) {
                Some(only) => self.known(only, false),
                None => opens.clone(),
            };
            for r in who.iter().filter(|r| opens.contains(r)) {
                let access = rules.field_access(&m.name, action, f, r);
                self.may(access, r, &format!("{action} {}.{f}", m.name));
            }
        }
        for f in s.only.keys().filter(|f| !s.fields.contains(f)) {
            self.problem(format!("only names {f}, which is not among the fields"));
        }
        self.actions(m);
        self.parts(m);
        match s.kind {
            Kind::Create => self.create_form(m, &opens),
            Kind::Edit => self.preset(m),
            _ if !s.preset.is_empty() => self.problem("preset is for forms".into()),
            _ => {}
        }
    }

    fn actions(&mut self, m: &Model) {
        for (action, roles) in &self.s.actions {
            if let "search" | "share" = action.as_str() {
                let can = match action.as_str() {
                    "search" => self.s.kind == Kind::List && searchable(m),
                    _ => self.s.kind == Kind::Detail && !self.rules.shares(&m.name).is_empty(),
                };
                if !can {
                    self.problem(match action.as_str() {
                        "search" if !searchable(m) => format!(
                            "{} has nothing to search: mark its text with @search, or take search out",
                            m.name
                        ),
                        _ => format!("{} cannot offer {action} here", m.name),
                    });
                }
                self.known(roles, false);
                continue;
            }
            if self.rules.sets(m).iter().any(|(f, _)| f == action) {
                for r in self.known(roles, false) {
                    let access = self.rules.field_access(&m.name, "update", action, &r);
                    self.may(access, &r, &format!("change {}.{action}", m.name));
                }
                continue;
            }
            let own = m.access.custom(action).is_some();
            if !own && !["create", "update", "delete"].contains(&action.as_str()) {
                self.problem(format!("{} has no action {action}", m.name));
                continue;
            }
            let roles = self.known(roles, false);
            if own {
                // The matrix has no column for an app's own actions.
                self.say(
                    Level::Note,
                    format!("who may {action} is not checked: it is the app's own action"),
                );
                continue;
            }
            for r in roles {
                let access = self.rules.access(&m.name, action, &r);
                self.may(access, &r, &format!("{action} {}", m.name));
            }
        }
    }

    fn parts(&mut self, m: &Model) {
        for p in &self.s.parts {
            let Some(part) = self.rules.schema.model(p) else {
                self.problem(format!("there is no model {p}"));
                continue;
            };
            let refers =
                |f: &Field| matches!(&f.ty, FieldType::Ref { target } if *target == m.name);
            if !part.fields.values().any(refers) {
                self.problem(format!("{p} has no reference to {}", m.name));
            }
        }
    }

    fn create_form(&mut self, m: &Model, opens: &[String]) {
        let s = self.s;
        for f in m.fields.values().filter(|f| shown(m, f) && required(f)) {
            if !s.fields.contains(&f.name) && !s.preset.contains_key(&f.name) {
                self.problem(format!("{} is required: ask for it or preset it", f.name));
            }
        }
        self.preset(m);
        for f in &s.fields {
            let caller = |r: &String| self.rules.is_caller(&m.name, "create", r, f);
            if !opens.is_empty() && opens.iter().all(caller) {
                self.say(
                    Level::Note,
                    format!("{f} can only be the caller: preset it instead of asking"),
                );
            }
        }
    }

    /// What the form sets without asking.
    fn preset(&mut self, m: &Model) {
        let s = self.s;
        for (f, value) in &s.preset {
            let Some(field) = m.fields.get(f) else {
                self.problem(format!("{} has no field {f}", m.name));
                continue;
            };
            if s.fields.contains(f) {
                self.problem(format!("{f} is both asked for and preset"));
            }
            match &field.ty {
                FieldType::Ref { target } if value == "caller" && self.rules.person(target) => {}
                FieldType::PrincipalRef if value == "caller" => {}
                FieldType::Ref { .. } | FieldType::PrincipalRef => {
                    self.problem(format!("{f} cannot be preset to {value}"));
                }
                FieldType::Enum { values, .. } if !values.contains(value) => {
                    self.problem(format!("{f} has no value {value}"));
                }
                FieldType::Enum { .. } => {}
                FieldType::Scalar {
                    scalar: Scalar::Timestamp,
                } if value == "now" => {}
                _ if value == "caller" || value == "now" => {
                    self.problem(format!("{f} cannot be preset to {value}"));
                }
                _ => {}
            }
        }
    }
}

/// What the rules allow that no screen offers: left out on purpose, or
/// forgotten.
fn unoffered(screens: &Screens, rules: &Rules, out: &mut Vec<Finding>) {
    let opens = |r: &String| screens.screens.iter().any(|s| s.roles.contains(r));
    // One note for a role left without a UI, not one for all it may do.
    let (people, without): (Vec<String>, Vec<String>) = rules.people().into_iter().partition(opens);
    let models = || {
        rules
            .schema
            .models
            .values()
            .filter(|m| rules.has_screens(m))
    };
    let reads = |r: &String| models().any(|m| rules.can(&m.name, "read", r));
    let without: Vec<String> = without.into_iter().filter(reads).collect();
    if !without.is_empty() {
        out.push(Finding {
            level: Level::Note,
            screen: None,
            message: format!("no screen is for {}", without.join(", ")),
        });
    }
    for m in models() {
        let of = || screens.screens.iter().filter(|s| s.model == m.name);
        let mut more: Vec<(&str, Vec<String>)> = rules
            .sets(m)
            .into_iter()
            .map(|(f, _)| (f, rules.who_sets(&m.name, f, &people)))
            .collect();
        if !rules.shares(&m.name).is_empty() {
            more.push(("share", people.clone()));
        }
        for (what, _) in more.iter().filter(|(what, who)| {
            let offers = |s: &Screen| s.actions.contains_key(*what);
            !who.is_empty() && !of().any(offers)
        }) {
            out.push(Finding {
                level: Level::Note,
                screen: None,
                message: match *what {
                    "share" => format!("{} can be shared, but no screen offers `share`", m.name),
                    f => format!("{}.{f} can be changed, but no screen offers `{f}`", m.name),
                },
            });
        }
        let home = rules.parent(m);
        for action in ["read", "create", "update", "delete"] {
            let offered = |role: &String| {
                screens.screens.iter().any(|s| {
                    // Kept there, or only listed.
                    (action == "read" || home == Some(s.model.as_str()))
                        && s.parts.contains(&m.name)
                        && s.roles.contains(role)
                }) || of().any(|s| {
                    let by_kind = match s.kind {
                        Kind::List | Kind::Detail => action == "read",
                        Kind::Create => action == "create",
                        Kind::Edit => action == "update",
                    };
                    (by_kind && s.roles.contains(role))
                        // A create or update button still needs its form.
                        || (action == "delete" && s.actions.get(action).is_some_and(|r| r.contains(role)))
                })
            };
            let missing: Vec<String> = rules
                .who(&m.name, action, &people)
                .into_iter()
                .filter(|r| {
                    action != "update" && action != "delete" || rules.can(&m.name, "read", r)
                })
                .filter(|r| !offered(r))
                .collect();
            if !missing.is_empty() {
                out.push(Finding {
                    level: Level::Note,
                    screen: None,
                    message: format!(
                        "{} may {action} {}, but no screen is for it",
                        missing.join(", "),
                        m.name
                    ),
                });
            }
        }
    }
}

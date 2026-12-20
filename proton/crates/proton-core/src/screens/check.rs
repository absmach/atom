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
    /// The change to the screen that takes the problem away, when there is
    /// one that keeps the rest of the screen as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<Fix>,
}

/// A change to one screen, made by [`Fix::apply`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "fix", rename_all = "snake_case")]
pub enum Fix {
    /// Take the screen out of the plan.
    Remove,
    /// Take a role off the screen.
    Leave { role: String },
    /// Take an action away, from one role or from everyone.
    Unoffer {
        action: String,
        role: Option<String>,
    },
    /// Stop showing a field to one role, or to everyone.
    Hide { field: String, role: Option<String> },
    /// Ask for a field.
    Ask { field: String },
    /// Stop setting a field without asking, or setting any.
    Unpreset { field: Option<String> },
    /// Stop listing a model on the page.
    Unpart { model: String },
}

impl Fix {
    /// What the change does, for a button.
    pub fn label(&self) -> String {
        match self {
            Fix::Remove => "Leave the screen out".into(),
            Fix::Leave { role } => format!("Take {role} off it"),
            Fix::Unoffer { action, role: None } => format!("Take {action} out"),
            Fix::Unoffer {
                action,
                role: Some(r),
            } => format!("Take {action} away from {r}"),
            Fix::Hide { field, role: None } => format!("Take {field} out"),
            Fix::Hide {
                field,
                role: Some(r),
            } => format!("Hide {field} from {r}"),
            Fix::Ask { field } => format!("Ask for {field}"),
            Fix::Unpreset { field: Some(f) } => format!("Stop presetting {f}"),
            Fix::Unpreset { field: None } => "Take the presets out".into(),
            Fix::Unpart { model } => format!("Stop listing {model}"),
        }
    }

    /// Change the screen `id` in `screens`.
    pub fn apply(&self, screens: &mut Screens, id: &str) {
        if *self == Fix::Remove {
            screens.remove(id);
            return;
        }
        let Some(s) = screens.screens.iter_mut().find(|s| s.id == id) else {
            return;
        };
        match self {
            Fix::Remove => {}
            Fix::Leave { role } => s.leave(role),
            Fix::Unoffer { action, role: None } => drop(s.actions.shift_remove(action)),
            Fix::Unoffer {
                action,
                role: Some(r),
            } => {
                if let Some(roles) = s.actions.get_mut(action) {
                    roles.retain(|x| x != r);
                    if roles.is_empty() {
                        s.actions.shift_remove(action);
                    }
                }
            }
            Fix::Hide { field, role } => {
                let all = s.roles.clone();
                let who = s.only.entry(field.clone()).or_insert(all);
                who.retain(|x| role.as_ref().is_some_and(|r| x != r));
                if who.is_empty() {
                    s.only.shift_remove(field);
                    s.fields.retain(|f| f != field);
                }
            }
            Fix::Ask { field } => {
                s.preset.shift_remove(field);
                if !s.fields.contains(field) {
                    s.fields.push(field.clone());
                }
            }
            Fix::Unpreset { field: Some(f) } => drop(s.preset.shift_remove(f)),
            Fix::Unpreset { field: None } => s.preset.clear(),
            Fix::Unpart { model } => s.parts.retain(|p| p != model),
        }
    }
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
        self.fixed(level, message, None);
    }

    fn fixed(&mut self, level: Level, message: String, fix: Option<Fix>) {
        let screen = Some(self.s.id.clone());
        self.out.push(Finding {
            level,
            screen,
            message,
            fix,
        });
    }

    fn problem(&mut self, message: String) {
        self.say(Level::Problem, message);
    }

    fn fix(&mut self, message: String, fix: Fix) {
        self.fixed(Level::Problem, message, Some(fix));
    }

    /// Whether `role` may do `what`, saying so, and how to undo it, when it
    /// may not.
    fn may(&mut self, access: &Access, role: &str, what: &str, fix: impl FnOnce(String) -> Fix) {
        match access {
            Access::No => self.fix(format!("{role} may never {what}"), fix(role.into())),
            Access::Unknown => self.say(
                Level::Note,
                format!("the solver could not tell whether {role} may {what}"),
            ),
            Access::Yes | Access::When(_) => {}
        }
    }

    /// The roles that exist, of those the screen names in one place.
    /// `fix` takes a role out of the place that names it.
    fn known(&mut self, roles: &[String], opens: bool, fix: impl Fn(String) -> Fix) -> Vec<String> {
        let mut known = Vec::new();
        for r in roles {
            if !self.rules.roles.contains(&r.as_str()) {
                self.fix(format!("there is no role {r}"), fix(r.clone()));
            } else if !opens && !self.s.roles.contains(r) {
                self.fix(
                    format!("{r} is named here but does not open the screen"),
                    fix(r.clone()),
                );
            } else {
                known.push(r.clone());
            }
        }
        known
    }

    fn screen(&mut self, m: &Model) {
        let (s, rules) = (self.s, self.rules);
        if s.roles.is_empty() {
            self.fix("nobody opens it: name its roles".into(), Fix::Remove);
        }
        let action = needs(s.kind);
        let opens: Vec<String> = self
            .known(&s.roles, true, |role| Fix::Leave { role })
            .into_iter()
            .filter(|r| {
                let access = rules.access(&m.name, action, r);
                self.may(access, r, &format!("{action} {}", m.name), |role| {
                    Fix::Leave { role }
                });
                *access != Access::No
            })
            .collect();
        for f in &s.fields {
            let hide = || Fix::Hide {
                field: f.clone(),
                role: None,
            };
            let Some(field) = m.fields.get(f) else {
                self.fix(format!("{} has no field {f}", m.name), hide());
                continue;
            };
            if matches!(field.ty, FieldType::Roles) {
                self.fix(
                    format!("{f} holds roles, which are set on memberships"),
                    hide(),
                );
            }
            // A create rule covers the whole record.
            if s.kind == Kind::Create {
                continue;
            }
            let who = match s.only.get(f) {
                Some(only) => self.known(only, false, |role| Fix::Hide {
                    field: f.clone(),
                    role: Some(role),
                }),
                None => opens.clone(),
            };
            for r in who.iter().filter(|r| opens.contains(r)) {
                let access = rules.field_access(&m.name, action, f, r);
                self.may(access, r, &format!("{action} {}.{f}", m.name), |role| {
                    Fix::Hide {
                        field: f.clone(),
                        role: Some(role),
                    }
                });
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
            _ if !s.preset.is_empty() => {
                self.fix("preset is for forms".into(), Fix::Unpreset { field: None })
            }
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
                    let fix = Fix::Unoffer {
                        action: action.clone(),
                        role: None,
                    };
                    self.fix(match action.as_str() {
                        "search" if !searchable(m) => format!(
                            "{} has nothing to search: mark its text with @search, or take search out",
                            m.name
                        ),
                        _ => format!("{} cannot offer {action} here", m.name),
                    }, fix);
                }
                self.known(roles, false, unoffer(action));
                continue;
            }
            if self.rules.sets(m).iter().any(|(f, _)| f == action) {
                for r in self.known(roles, false, unoffer(action)) {
                    let access = self.rules.field_access(&m.name, "update", action, &r);
                    let what = format!("change {}.{action}", m.name);
                    self.may(access, &r, &what, unoffer(action));
                }
                continue;
            }
            let own = m.access.custom(action).is_some();
            if !own && !["create", "update", "delete"].contains(&action.as_str()) {
                let fix = Fix::Unoffer {
                    action: action.clone(),
                    role: None,
                };
                self.fix(format!("{} has no action {action}", m.name), fix);
                continue;
            }
            let roles = self.known(roles, false, unoffer(action));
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
                self.may(access, &r, &format!("{action} {}", m.name), unoffer(action));
            }
        }
    }

    fn parts(&mut self, m: &Model) {
        for p in &self.s.parts {
            let unpart = || Fix::Unpart { model: p.clone() };
            let Some(part) = self.rules.schema.model(p) else {
                self.fix(format!("there is no model {p}"), unpart());
                continue;
            };
            let refers =
                |f: &Field| matches!(&f.ty, FieldType::Ref { target } if *target == m.name);
            if !part.fields.values().any(refers) {
                self.fix(format!("{p} has no reference to {}", m.name), unpart());
            }
        }
    }

    fn create_form(&mut self, m: &Model, opens: &[String]) {
        let s = self.s;
        for f in m.fields.values().filter(|f| shown(m, f) && required(f)) {
            if !s.fields.contains(&f.name) && !s.preset.contains_key(&f.name) {
                let fix = Fix::Ask {
                    field: f.name.clone(),
                };
                self.fix(
                    format!("{} is required: ask for it or preset it", f.name),
                    fix,
                );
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
            let unpreset = || Fix::Unpreset {
                field: Some(f.clone()),
            };
            let Some(field) = m.fields.get(f) else {
                self.fix(format!("{} has no field {f}", m.name), unpreset());
                continue;
            };
            if s.fields.contains(f) {
                self.fix(format!("{f} is both asked for and preset"), unpreset());
            }
            match &field.ty {
                FieldType::Ref { target } if value == "caller" && self.rules.person(target) => {}
                FieldType::PrincipalRef if value == "caller" => {}
                FieldType::Ref { .. } | FieldType::PrincipalRef => {
                    self.fix(format!("{f} cannot be preset to {value}"), unpreset());
                }
                FieldType::Enum { values, .. } if !values.contains(value) => {
                    self.fix(format!("{f} has no value {value}"), unpreset());
                }
                FieldType::Enum { .. } => {}
                FieldType::Scalar {
                    scalar: Scalar::Timestamp,
                } if value == "now" => {}
                _ if value == "caller" || value == "now" => {
                    self.fix(format!("{f} cannot be preset to {value}"), unpreset());
                }
                _ => {}
            }
        }
    }
}

/// Make every fix the check offers, again while fixes bring new problems
/// (a preset taken out leaves a field to ask for); what has no fix stays.
pub fn fix_all(screens: &mut Screens, rules: &Rules) {
    for _ in 0..4 {
        let found = check(screens, rules);
        let fixes: Vec<_> = found
            .into_iter()
            .filter(|f| f.level == Level::Problem)
            .filter_map(|f| Some((f.screen?, f.fix?)))
            .collect();
        if fixes.is_empty() {
            return;
        }
        for (id, fix) in &fixes {
            fix.apply(screens, id);
        }
    }
}

/// Take a role off `action`.
fn unoffer(action: &str) -> impl Fn(String) -> Fix + '_ {
    move |role| Fix::Unoffer {
        action: action.into(),
        role: Some(role),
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
            fix: None,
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
                fix: None,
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
                    fix: None,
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

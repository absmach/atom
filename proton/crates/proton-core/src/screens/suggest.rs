//! The screens the models and rules call for, as a start for a person to
//! change: a list and a page per model, and forms for whoever may write.

use super::rules::{required, shown, stamped, Access, Rules};
use super::{Kind, Screen, Screens};
use crate::schema::{Field, FieldType, Model, Scalar};
use indexmap::IndexMap;

/// How many fields a list shows.
const COLUMNS: usize = 6;

/// `OrderLine` as `order line`.
fn words(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push(' ');
        }
        out.extend(c.to_lowercase());
    }
    out
}

fn plural(s: &str) -> String {
    let before_y = s
        .strip_suffix('y')
        .filter(|b| !b.ends_with(['a', 'e', 'o', 'u']));
    match before_y {
        Some(b) => format!("{b}ies"),
        // Plural already, as in "working hours".
        None if s.ends_with('s') && !["ss", "us", "is"].iter().any(|e| s.ends_with(e)) => s.into(),
        None if ["s", "x", "ch", "sh"].iter().any(|e| s.ends_with(e)) => format!("{s}es"),
        None => format!("{s}s"),
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// The screens the models and rules call for, to start from.
pub fn suggest(rules: &Rules) -> Screens {
    let models: Vec<&Model> = rules
        .schema
        .models
        .values()
        .filter(|m| rules.has_screens(m))
        .collect();
    let mut screens = Vec::new();
    for m in &models {
        let parts = models.iter().filter(|p| rules.parent(p) == Some(&m.name));
        let parts: Vec<String> = parts.map(|p| p.name.clone()).collect();
        Suggestion { rules, m, parts }.add(&mut screens);
    }
    Screens { screens }
}

struct Suggestion<'a> {
    rules: &'a Rules<'a>,
    m: &'a Model,
    parts: Vec<String>,
}

impl Suggestion<'_> {
    fn add(self, out: &mut Vec<Screen>) {
        let (rules, m) = (self.rules, self.m);
        let name = words(&m.name);
        let readers = rules.who(&m.name, "read", &rules.people());
        let fields: Vec<String> = m
            .fields
            .values()
            .filter(|f| shown(m, f))
            .map(|f| f.name.clone())
            .collect();
        let inside = rules.parent(m).is_some();
        let mut columns: Vec<String> = fields
            .iter()
            .filter(|f| {
                !matches!(
                    m.fields[*f].ty,
                    FieldType::Scalar {
                        scalar: Scalar::Json
                    }
                )
            })
            .cloned()
            .collect();
        columns.sort_by_key(|f| rank(&m.fields[f]));
        columns.truncate(COLUMNS);
        let mut changes = IndexMap::new();
        for action in ["update", "delete"] {
            changes.insert(action, rules.who(&m.name, action, &readers));
        }
        // A page of its own where a list or the parent's page falls short.
        let detail = !self.parts.is_empty()
            || (inside && !changes["delete"].is_empty())
            || (!inside && columns.len() < fields.len());
        if !inside {
            let (own, all): (Vec<String>, Vec<String>) = readers
                .iter()
                .cloned()
                .partition(|r| rules.reads_own(&m.name, r));
            for (roles, title, mine) in [
                (all, plural(&name), false),
                (own, format!("my {}", plural(&name)), true),
            ] {
                let mut s = self.screen(Kind::List, &title, roles, &columns);
                if mine {
                    // A column that only ever names the reader says nothing.
                    let (model, roles) = (&m.name, s.roles.clone());
                    s.fields
                        .retain(|f| !roles.iter().all(|r| rules.is_caller(model, "read", r, f)));
                }
                let creators = rules.who(&m.name, "create", &s.roles);
                offer(&mut s, "create", creators);
                if !detail {
                    for (action, roles) in &changes {
                        offer(&mut s, action, roles.clone());
                    }
                }
                push(out, s);
            }
        }
        if detail {
            let mut s = self.screen(Kind::Detail, &name, readers.clone(), &fields);
            for (action, roles) in &changes {
                offer(&mut s, action, roles.clone());
            }
            s.parts = self.parts.clone();
            push(out, s);
        }
        push(out, self.create_form(&name, &fields));
        push(
            out,
            self.edit_form(&name, &fields, changes["update"].clone()),
        );
    }

    fn screen(&self, kind: Kind, title: &str, roles: Vec<String>, fields: &[String]) -> Screen {
        let mut s = Screen {
            id: title.replace(' ', "-"),
            title: capital(title),
            kind,
            model: self.m.name.clone(),
            roles,
            fields: Vec::new(),
            only: IndexMap::new(),
            actions: IndexMap::new(),
            preset: IndexMap::new(),
            parts: Vec::new(),
        };
        let action = match kind {
            Kind::Edit => "update",
            // A create rule covers the whole record.
            Kind::Create => {
                s.fields = fields.to_vec();
                return s;
            }
            Kind::List | Kind::Detail => "read",
        };
        for f in fields {
            let may =
                |r: &&String| *self.rules.field_access(&self.m.name, action, f, r) != Access::No;
            let who: Vec<String> = s.roles.iter().filter(may).cloned().collect();
            if who.is_empty() {
                continue;
            }
            s.fields.push(f.clone());
            if who.len() < s.roles.len() {
                s.only.insert(f.clone(), who);
            }
        }
        s
    }

    fn create_form(&self, name: &str, fields: &[String]) -> Screen {
        let (rules, m) = (self.rules, self.m);
        let who = rules.who(&m.name, "create", &rules.people());
        let is_caller = |f: &String| who.iter().all(|r| rules.is_caller(&m.name, "create", r, f));
        let (preset, asked): (Vec<String>, Vec<String>) =
            fields.iter().cloned().partition(is_caller);
        // A state starts at its default: the app moves it on.
        let asked: Vec<String> = asked
            .into_iter()
            .filter(|f| {
                let f = &m.fields[f];
                !stamped(f) && (f.default.is_none() || !matches!(f.ty, FieldType::Enum { .. }))
            })
            .collect();
        let mut s = self.screen(Kind::Create, &format!("new {name}"), who, &asked);
        s.preset = preset.into_iter().map(|f| (f, "caller".into())).collect();
        for f in m.fields.values().filter(|f| stamped(f) && required(f)) {
            s.preset.insert(f.name.clone(), "now".into());
        }
        s
    }

    fn edit_form(&self, name: &str, fields: &[String], who: Vec<String>) -> Screen {
        // Changing who a record belongs to changes who may read it.
        let deciding = self.rules.deciding(&self.m.name);
        let safe: Vec<String> = fields
            .iter()
            .filter(|f| !deciding.contains(*f) && !stamped(&self.m.fields[*f]))
            .cloned()
            .collect();
        let fields = if safe.is_empty() { fields } else { &safe };
        self.screen(Kind::Edit, &format!("edit {name}"), who, fields)
    }
}

/// What a list has room for: the name, the state, what it points to and
/// when, and what may be empty last.
fn rank(f: &Field) -> u8 {
    match &f.ty {
        _ if matches!(f.name.as_str(), "name" | "title") => 0,
        FieldType::Enum { .. } => 1,
        _ if f.optional || stamped(f) => 4,
        FieldType::Ref { .. } | FieldType::PrincipalRef => 2,
        FieldType::Scalar {
            scalar: Scalar::Timestamp | Scalar::Date,
        } => 2,
        _ => 3,
    }
}

fn offer(s: &mut Screen, action: &str, roles: Vec<String>) {
    let roles: Vec<String> = roles.into_iter().filter(|r| s.roles.contains(r)).collect();
    if !roles.is_empty() {
        s.actions.insert(action.into(), roles);
    }
}

/// Keep a screen somebody may open.
fn push(out: &mut Vec<Screen>, mut s: Screen) {
    if !s.roles.is_empty() {
        // "Working hours" names both the list and the page.
        if out.iter().any(|o| o.id == s.id) {
            s.id = format!("{}-{}", s.id, s.kind.as_str());
        }
        out.push(s);
    }
}

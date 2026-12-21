//! Changing the screens by hand, one choice at a time, keeping to what the
//! rules allow: a role brings along only what it may see and do.

use super::rules::{required, searchable, shown, Access, Rules, MANAGE_ACCESS};
use super::{Kind, Screen, Screens};
use crate::schema::{FieldType, Model};

/// What a screen could have: every choice with the roles it can be for.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Choices {
    /// Who could open it.
    pub roles: Vec<String>,
    /// Of the roles that open it, who may see or change each field.
    pub fields: Vec<(String, Vec<String>)>,
    /// Fields a record cannot be made without.
    pub required: Vec<String>,
    /// Of the roles that open it, who may do each action.
    pub actions: Vec<(String, Vec<String>)>,
    /// Models whose records could be listed on its page.
    pub parts: Vec<String>,
}

pub fn choices(s: &Screen, rules: &Rules) -> Choices {
    let Some(m) = rules.schema.model(&s.model) else {
        return Choices::default();
    };
    let fields: Vec<_> = m
        .fields
        .values()
        .filter(|f| shown(m, f) && !s.preset.contains_key(&f.name))
        .map(|f| (f.name.clone(), may(s, rules, &f.name, &s.roles)))
        .filter(|(_, who)| !who.is_empty())
        .collect();
    let required = fields
        .iter()
        .filter(|(f, _)| s.kind == Kind::Create && required(&m.fields[f]))
        .map(|(f, _)| f.clone())
        .collect();
    let offers: &[&str] = match s.kind {
        Kind::List => &["create", "update", "delete"],
        Kind::Detail => &["update", "delete"],
        Kind::Create | Kind::Edit => &[],
    };
    let mut actions: Vec<_> = offers
        .iter()
        .map(|a| (a.to_string(), rules.who(&m.name, a, &s.roles)))
        .filter(|(_, who)| !who.is_empty())
        .collect();
    if !offers.is_empty() {
        // The matrix says nothing of an app's own actions: the person knows.
        let own = m.access.custom.keys().filter(|a| *a != MANAGE_ACCESS);
        actions.extend(own.map(|a| (a.clone(), s.roles.clone())));
        if s.kind == Kind::Detail {
            let sets = rules.sets(m).into_iter();
            actions.extend(sets.map(|(f, _)| (f.into(), rules.who_sets(&m.name, f, &s.roles))));
        }
        let also = match s.kind {
            Kind::List => ("search", searchable(m)),
            _ => ("share", !rules.shares(&m.name).is_empty()),
        };
        if also.1 {
            actions.push((also.0.into(), s.roles.clone()));
        }
    }
    let refers = |p: &Model| {
        p.fields
            .values()
            .any(|f| matches!(&f.ty, FieldType::Ref { target } if *target == m.name))
    };
    let parts = rules.schema.models.values().filter(|p| {
        s.kind == Kind::Detail && p.name != m.name && refers(p) && rules.has_screens(p)
    });
    Choices {
        roles: rules.who(&m.name, needs(s.kind), &rules.people()),
        fields,
        required,
        actions,
        parts: parts.map(|p| p.name.clone()).collect(),
    }
}

/// What a role must be allowed to open the screen.
pub fn needs(kind: Kind) -> &'static str {
    match kind {
        Kind::List | Kind::Detail => "read",
        Kind::Create => "create",
        Kind::Edit => "update",
    }
}

/// Of `roles`, who may see the field, or change it on an edit form.
fn may(s: &Screen, rules: &Rules, field: &str, roles: &[String]) -> Vec<String> {
    let of = |r: &&String| {
        // A create rule covers the whole record.
        s.kind == Kind::Create
            || *rules.field_access(&s.model, needs(s.kind), field, r) != Access::No
    };
    roles.iter().filter(of).cloned().collect()
}

/// Put `item` in or take it out.
fn toggle(items: &mut Vec<String>, item: &str) {
    match items.iter().position(|i| i == item) {
        Some(i) => drop(items.remove(i)),
        None => items.push(item.into()),
    }
}

impl Screen {
    pub fn toggle_role(&mut self, role: &str, rules: &Rules) {
        if self.roles.iter().any(|r| r == role) {
            self.leave(role);
            return;
        }
        for f in &self.fields {
            let sees = !may(self, rules, f, &[role.to_string()]).is_empty();
            match self.only.get_mut(f) {
                Some(only) if sees => only.push(role.into()),
                None if !sees => drop(self.only.insert(f.clone(), self.roles.clone())),
                _ => {}
            }
        }
        self.roles.push(role.into());
    }

    pub(super) fn leave(&mut self, role: &str) {
        self.roles.retain(|r| r != role);
        for roles in self.only.values_mut().chain(self.actions.values_mut()) {
            roles.retain(|r| r != role);
        }
        self.actions.retain(|_, roles| !roles.is_empty());
        // Nobody left here sees these.
        let only = &self.only;
        self.fields
            .retain(|f| only.get(f).is_none_or(|roles| !roles.is_empty()));
        let all = self.roles.len();
        self.only
            .retain(|_, roles| !roles.is_empty() && roles.len() < all);
    }

    pub fn toggle_field(&mut self, field: &str, rules: &Rules) {
        toggle(&mut self.fields, field);
        self.only.shift_remove(field);
        let who = may(self, rules, field, &self.roles);
        if self.fields.iter().any(|f| f == field) && who.len() < self.roles.len() {
            self.only.insert(field.into(), who);
        }
    }

    pub fn toggle_action(&mut self, action: &str, role: &str) {
        let roles = self.actions.entry(action.into()).or_default();
        toggle(roles, role);
        if roles.is_empty() {
            self.actions.shift_remove(action);
        }
    }

    pub fn toggle_part(&mut self, model: &str) {
        toggle(&mut self.parts, model);
    }
}

impl Screens {
    /// Put a screen beside the others of its model.
    pub fn add(&mut self, s: Screen) {
        let last = self.screens.iter().rposition(|o| o.model == s.model);
        let at = last.map_or(self.screens.len(), |i| i + 1);
        self.screens.insert(at, s);
    }

    pub fn remove(&mut self, id: &str) {
        self.screens.retain(|s| s.id != id);
    }

    /// Give a role the screens suggested for it, or take every screen away
    /// from it; a screen nobody opens goes.
    pub fn toggle_person(&mut self, role: &str, suggested: &Screens, rules: &Rules) {
        let opens = |s: &Screen| s.roles.iter().any(|r| r == role);
        if self.screens.iter().any(opens) {
            self.screens.iter_mut().for_each(|s| s.leave(role));
            self.screens.retain(|s| !s.roles.is_empty());
            return;
        }
        for want in suggested.screens.iter().filter(|s| opens(s)) {
            if !self.screens.iter().any(|s| s.id == want.id) {
                let mut new = want.clone();
                let others = new.roles.iter().filter(|r| *r != role);
                for r in others.cloned().collect::<Vec<_>>() {
                    new.leave(&r);
                }
                self.add(new);
                continue;
            }
            for s in self.screens.iter_mut().filter(|s| s.id == want.id) {
                s.toggle_role(role, rules);
                for (action, roles) in &want.actions {
                    if roles.iter().any(|r| r == role) {
                        s.toggle_action(action, role);
                    }
                }
            }
        }
    }
}

//! Index advice: the indexes the generated row filters and list queries
//! lean on, read off the rules, that the schema does not declare yet.
//!
//! - A field a read rule compares (with the caller, a value or `now`)
//!   wants an index, after the tenant column when the model lives in a
//!   tenant, since every filter starts with the tenant.
//! - A membership check (`resource.members.contains(principal)`) looks up
//!   the join table by both its columns, whatever the rule decides. A list
//!   starts from the caller instead, so for a read rule the caller's column
//!   comes first; such an index serves the checks too.
//! - A read rule that follows references (`resource.post.author`) lists by
//!   starting from the records at the end and coming back through each
//!   reference column, which wants an index. The id it holds is in one
//!   tenant, so an index led by the column alone, or after the tenant's, does.
//!
//! The rules of other actions are asked about one record, found by its id,
//! so what they compare on that record wants no index.
//!
//! Advice already covered by the leading columns of an index, a unique
//! constraint or the primary key is left out.
//!
//! Beside the rules, [`references`] names the references that no index
//! finds, and [`covered`] the declared indexes that another one makes
//! needless.

use crate::policy::{Action, FieldAction, Pred, Rule, Target, Term};
use crate::schema::{Field, FieldType, Model, Origin, Schema, Scope};
use crate::sql::{Dialect, Lookups};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// In how many permits of a model a condition is worth one rule of its own.
const REPEATED: usize = 4;

/// A condition on the record or its tenant that many permits of a model ask
/// for: one `forbid` can say it for all of them, and for those to come.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Repeated {
    pub model: String,
    pub condition: String,
    /// Where the permits are: `schema/app.cedar policy 2`.
    pub permits: Vec<String>,
    /// The rule to start from. Whoever keeps access without the condition
    /// belongs in its `unless` too.
    pub forbid: String,
}

/// Conditions on the record that at least [`REPEATED`] permits of one model
/// join with `&&`.
pub fn repeated(schema: &Schema) -> Vec<Repeated> {
    // By model and condition: the permits, and the actions they give.
    type Found = (BTreeSet<String>, BTreeSet<String>);
    let mut found: BTreeMap<(String, String), Found> = BTreeMap::new();
    for policy in crate::cedar::written(schema) {
        if policy.deny {
            continue;
        }
        let mut conditions = Vec::new();
        shared(&policy.pred, &mut conditions);
        for condition in conditions {
            let Some(text) = crate::cedar::in_cedar(schema, &policy.model, &condition) else {
                continue;
            };
            let at = found.entry((policy.model.clone(), text)).or_default();
            at.0.insert(policy.path.clone());
            at.1.extend(policy.targets.iter().map(Target::id));
        }
    }
    // Conditions that the same permits ask for are one.
    let mut merged: BTreeMap<(String, Found), Vec<String>> = BTreeMap::new();
    for ((model, condition), at) in found {
        if at.0.len() >= REPEATED {
            merged.entry((model, at)).or_default().push(condition);
        }
    }
    merged
        .into_iter()
        .map(|((model, (permits, actions)), conditions)| {
            let condition = conditions.join(" && ");
            let actions: Vec<String> = actions
                .iter()
                .map(|a| format!("Action::\"{a}\""))
                .collect();
            Repeated {
                forbid: format!(
                    "forbid (principal, action in [{}], resource is {model}) unless {{ {condition} }};",
                    actions.join(", ")
                ),
                model,
                condition,
                permits: permits.into_iter().collect(),
            }
        })
        .collect()
}

/// The conditions on the record alone that `p` joins with others by `&&`, or
/// that are all it asks for, each with the `has` it needs. One side of a `||`
/// that is about the record alone is left out: it lets more people in, and
/// asks nothing of the others.
fn shared(p: &Pred, out: &mut Vec<Pred>) {
    let mut parts = Vec::new();
    crate::cedar::joined(p, &mut parts);
    for part in &parts {
        match part {
            // `has` alone guards what follows it, as in
            // `resource has handler && resource.handler == principal`.
            Pred::IsSet { .. } => {}
            p if on_record(p) => {
                let mut read = Vec::new();
                paths(p, &mut read);
                let guards = parts.iter().filter(|g| match g {
                    Pred::IsSet { path } => read.iter().any(|r| r.0.starts_with(&path.0)),
                    _ => false,
                });
                let mut all: Vec<Pred> = guards.map(|g| (*g).clone()).collect();
                all.push((*p).clone());
                out.push(match all.len() {
                    1 => all.remove(0),
                    _ => Pred::and(all),
                });
            }
            Pred::Or { args } => {
                let asks = args.iter().filter(|a| !on_record(a));
                asks.for_each(|a| shared(a, out));
            }
            _ => {}
        }
    }
}

/// Whether `p` is about the record and what it refers to, whoever asks.
fn on_record(p: &Pred) -> bool {
    fn term(t: &Term) -> bool {
        match t {
            Term::Caller | Term::CallerKind => false,
            Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => term(lhs) && term(rhs),
            Term::Field { .. }
            | Term::Record
            | Term::Lit { .. }
            | Term::Now
            | Term::Clock { .. } => true,
        }
    }
    match p {
        Pred::And { args } | Pred::Or { args } => args.iter().all(on_record),
        Pred::Not { arg } => on_record(arg),
        Pred::Cmp { lhs, rhs, .. } => {
            term(lhs) && term(rhs) && (lhs.reads_row() || rhs.reads_row())
        }
        Pred::InList { term: t, .. } | Pred::In { elem: t, .. } => term(t),
        Pred::IsSet { .. } => true,
        Pred::True
        | Pred::False
        | Pred::HasRole { .. }
        | Pred::PlatformRole { .. }
        | Pred::Context { .. }
        | Pred::Fits { .. }
        | Pred::Granted { .. } => false,
    }
}

/// The fields `p` compares.
fn paths<'a>(p: &'a Pred, out: &mut Vec<&'a crate::policy::Path>) {
    fn term<'a>(t: &'a Term, out: &mut Vec<&'a crate::policy::Path>) {
        match t {
            Term::Field { path } => out.push(path),
            Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => {
                term(lhs, out);
                term(rhs, out);
            }
            _ => {}
        }
    }
    match p {
        Pred::And { args } | Pred::Or { args } => args.iter().for_each(|a| paths(a, out)),
        Pred::Not { arg } => paths(arg, out),
        Pred::Cmp { lhs, rhs, .. } => {
            term(lhs, out);
            term(rhs, out);
        }
        Pred::InList { term: t, .. } | Pred::In { elem: t, .. } => term(t, out),
        _ => {}
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Advice {
    pub model: String,
    /// Field names, in index order, as `@indexes` takes them.
    pub fields: Vec<String>,
    pub reason: String,
    /// An index the model has on the compared field alone. It finds the same
    /// rows, then drops those of other tenants, so the advised one may be
    /// worth little.
    pub has: Option<Vec<String>>,
    /// The model is declared in the sources (not generated), so the index
    /// can be added there with `@indexes`.
    pub declarable: bool,
}

/// The column lists an index already serves: declared indexes, unique
/// constraints and the keys.
fn existing(m: &Model) -> Vec<Vec<String>> {
    let tenant = tenant_field(m);
    let mut out: Vec<Vec<String>> = m.indexes.clone();
    out.push(vec!["id".into()]);
    if let Some(t) = &tenant {
        out.push(vec![t.clone(), "id".into()]);
    }
    for f in m.fields.values().filter(|f| f.unique) {
        match &tenant {
            Some(t) if *t != f.name => out.push(vec![t.clone(), f.name.clone()]),
            _ => out.push(vec![f.name.clone()]),
        }
    }
    // Of a model with deleted records these hold the live ones only.
    if m.soft_delete.is_none() {
        out.extend(m.uniques.iter().cloned());
    }
    out
}

/// The index of `m` that leads with `field`, if there is one: declared,
/// unique, or the one Proton gives a reference to a parent.
fn leading_with(m: &Model, field: &str) -> Option<Vec<String>> {
    let parent = m.parents.iter().any(|p| p == field)
        && matches!(
            m.fields.get(field).map(|f| &f.ty),
            Some(FieldType::Ref { .. })
        );
    existing(m)
        .into_iter()
        .find(|ix| ix.first().is_some_and(|f| f == field))
        .or_else(|| parent.then(|| vec![field.to_string()]))
}

fn tenant_field(m: &Model) -> Option<String> {
    match &m.scope {
        Scope::Tenant { field } => Some(field.clone()),
        _ => None,
    }
}

/// Whether an index holds the records of a tenant in the order of `field`: a
/// list sorted by it is read in that order then, in place of sorting them all.
pub fn orders(m: &Model, field: &str) -> bool {
    let tenant = tenant_field(m);
    existing(m).iter().any(|ix| {
        let mut fields = ix.iter();
        (tenant.is_none() || fields.next() == tenant.as_ref())
            && fields.next().is_some_and(|f| f == field)
    })
}

/// Whether an index holds the records with one value of `held`, of a tenant,
/// in the order of `field`: `owner, made`, with the tenant before or between.
/// In any order, without a field.
pub(crate) fn orders_held(m: &Model, held: &str, field: Option<&str>) -> bool {
    let tenant = tenant_field(m);
    existing(m).iter().any(|ix| {
        let mut rest = ix.iter().filter(|f| Some(*f) != tenant.as_ref());
        let first = rest.next().is_some_and(|f| f == held);
        let Some(field) = field else {
            return first;
        };
        let sorted = ix.iter().position(|f| f == field);
        let after = ix.iter().position(|f| Some(f) == tenant.as_ref());
        first && rest.next().is_some_and(|f| f == field) && after.is_none_or(|t| Some(t) < sorted)
    })
}

/// Whether an index finds the records of `m` by a field: alone, or after the
/// tenant, which a list always has.
fn finds(by: &Lookups, m: &Model, field: &str) -> bool {
    let within = |t: String| by.led_by(m, &[&t, field]);
    by.led_by(m, &[field]) || tenant_field(m).is_some_and(within)
}

/// Every index the read rules would use and the schema lacks.
pub fn advise(schema: &Schema, d: Dialect) -> Vec<Advice> {
    for_rules(&Lookups::new(schema, d))
}

fn for_rules(by: &Lookups) -> Vec<Advice> {
    let schema = by.schema;
    let mut out: Vec<Advice> = Vec::new();
    for m in schema.models.values() {
        let mut rules: Vec<(&str, &Pred)> = Vec::new();
        if let Some(r) = m.access.action(Action::Read) {
            rules.extend(r.allow.iter().chain(r.deny.iter()).map(|p| ("read", p)));
        }
        for (f, rs) in &m.access.fields {
            if let Some(r) = rs.get(&FieldAction::Read) {
                rules.extend(
                    r.allow
                        .iter()
                        .chain(r.deny.iter())
                        .map(move |p| (f.as_str(), p)),
                );
            }
        }
        for (what, p) in rules {
            visit(by, m, what, true, p, &mut out);
        }
        let of = |what: String, r: &'_ Rule| -> Vec<(String, Pred)> {
            let preds = r.allow.iter().chain(r.deny.iter());
            preds.map(|p| (what.clone(), p.clone())).collect()
        };
        let mut others = Vec::new();
        for (a, r) in m.access.actions.iter().filter(|(a, _)| **a != Action::Read) {
            others.extend(of(a.as_str().into(), r));
        }
        for (f, rs) in &m.access.fields {
            if let Some(r) = rs.get(&FieldAction::Update) {
                others.extend(of(format!("update.{f}"), r));
            }
        }
        for (name, r) in &m.access.custom {
            others.extend(of(name.clone(), r));
        }
        for (what, p) in &others {
            visit(by, m, what, false, p, &mut out);
        }
    }
    let mut kept: Vec<Advice> = Vec::new();
    for a in out {
        let m = &schema.models[&a.model];
        // On a built-in there is nowhere to write it.
        if matches!(m.origin, Origin::Prelude | Origin::Extended) {
            continue;
        }
        let fields: Vec<&str> = a.fields.iter().map(String::as_str).collect();
        let covered =
            existing(m).iter().any(|ix| ix.starts_with(&a.fields)) || by.led_by(m, &fields);
        if !covered
            && !kept
                .iter()
                .any(|k| k.model == a.model && k.fields == a.fields)
        {
            kept.push(a);
        }
    }
    kept
}

/// Whether `@indexes` can be written on the model: not on one of the
/// built-ins, though a project may add fields to it.
fn declared(m: &Model) -> bool {
    m.origin == Origin::Project && !m.external
}

/// The references that no index finds records by, and no advice for the rules
/// ([`advise`]) names. Deleting what one refers to looks for the records that
/// still do: in the tenant, where the key holds it too, and otherwise (a
/// person may be in several) by the reference alone.
pub fn references(schema: &Schema, d: Dialect) -> Vec<Advice> {
    let by = Lookups::new(schema, d);
    for_references(&by, &for_rules(&by))
}

fn for_references(by: &Lookups, advised: &[Advice]) -> Vec<Advice> {
    let schema = by.schema;
    let mut out = Vec::new();
    for m in schema.models.values().filter(|m| declared(m)) {
        let tenant = tenant_field(m);
        for f in m
            .fields
            .values()
            .filter(|f| Some(&f.name) != tenant.as_ref())
        {
            let of = match &f.ty {
                FieldType::Ref { target } => target,
                FieldType::PrincipalRef => "caller",
                _ => continue,
            };
            let tied = schema.tied_by_key(m, f).is_some();
            let named = |a: &Advice| {
                let after = tied && a.fields.first() == tenant.as_ref();
                a.model == m.name && a.fields.get(usize::from(after)) == Some(&f.name)
            };
            let alone = by.led_by(m, &[&f.name]);
            let listed = finds(by, m, &f.name);
            if alone || (tied && listed) || advised.iter().any(named) {
                continue;
            }
            let (model, name) = (&m.name, &f.name);
            out.push(Advice {
                model: model.clone(),
                fields: vec![name.clone()],
                reason: match listed {
                    false => format!(
                        "no index finds records of {model} by `{name}`, so deleting one {of} \
                         reads them all, and so does a list filtered by it"
                    ),
                    true => format!(
                        "an index finds records of {model} by `{name}` in one tenant only, so \
                         deleting one {of} reads them all"
                    ),
                },
                has: None,
                declarable: true,
            });
        }
    }
    out
}

/// A declared index that another one makes needless.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Covered {
    pub model: String,
    /// As `@indexes` has them.
    pub fields: Vec<String>,
    /// The fields of the other index, which start with the same.
    pub by: Vec<String>,
}

/// The declared indexes whose fields another index, or a unique key, starts
/// with: it finds the same records in the same order, and each index makes
/// every write slower.
pub fn covered(schema: &Schema) -> Vec<Covered> {
    let mut out = Vec::new();
    for m in schema.models.values().filter(|m| declared(m)) {
        let all = existing(m);
        let (own, keys) = all.split_at(m.indexes.len());
        // Of a model with deleted records a key holds the live ones only.
        let keys = if m.soft_delete.is_none() { keys } else { &[] };
        for ix in own {
            let longer = own.iter().filter(|o| o.len() > ix.len());
            let by = longer.chain(keys).find(|o| o.starts_with(ix));
            out.extend(by.map(|by| Covered {
                model: m.name.clone(),
                fields: ix.clone(),
                by: by.clone(),
            }));
        }
    }
    out
}

/// The models of callers whose names a search reads one by one. It looks
/// through them without being told, but only `@search name: String` in the
/// entity gives them an index, on PostgreSQL. A record is found by any of its
/// fields, so without this index those of the others do not help either.
pub fn unindexed_names(schema: &Schema) -> Vec<String> {
    let afar = schema.searched_from_afar();
    let bare = schema.models.values().filter(|m| {
        let reached = |f: &Field| {
            afar.iter()
                .any(|(n, g)| (&n.name, &g.name) == (&m.name, &f.name))
        };
        m.searched().any(|f| f.search.is_none() && !reached(f))
    });
    bare.map(|m| m.name.clone()).collect()
}

/// All that is advised, for the rules and for the references.
pub fn all(schema: &Schema, d: Dialect) -> Vec<Advice> {
    let by = Lookups::new(schema, d);
    let mut out = for_rules(&by);
    out.extend(for_references(&by, &out));
    out
}

/// What would be advised beside `now` ([`all`]) if `model` did not declare its
/// index on `fields`: what that index is for. Empty when nothing needs it.
pub fn without(
    schema: &Schema,
    now: &[Advice],
    model: &str,
    fields: &[String],
    d: Dialect,
) -> Vec<Advice> {
    let mut less = schema.clone();
    if let Some(m) = less.models.get_mut(model) {
        m.indexes.retain(|ix| ix != fields);
    }
    let mut then = all(&less, d);
    then.retain(|a| {
        !now.iter()
            .any(|n| n.model == a.model && n.fields == a.fields)
    });
    then
}

/// `lists`: the rule filters lists, rather than being asked about one record.
fn visit(by: &Lookups, m: &Model, what: &str, lists: bool, p: &Pred, out: &mut Vec<Advice>) {
    let rule = match (lists, what) {
        (true, "read") => "the read rule".to_string(),
        (true, field) => format!("the read rule of `{field}`"),
        (false, action) => format!("the `{action}` rule"),
    };
    let compared = |o: &Model, f: &str, out: &mut Vec<Advice>| {
        let tenant = tenant_field(o);
        if !lists || tenant.as_deref() == Some(f) || !o.fields.contains_key(f) {
            return;
        }
        let mut fields: Vec<String> = tenant.into_iter().collect();
        fields.push(f.to_string());
        let what = match o.name == m.name {
            true => format!("`{f}`"),
            false => format!("`{}.{f}`", o.name),
        };
        out.push(Advice {
            model: o.name.clone(),
            fields,
            reason: format!(
                "{rule} of {} compares {what}, so lists filter on it",
                m.name
            ),
            has: leading_with(o, f),
            declarable: !o.join,
        });
    };
    // The model at the end of `refs`, advising on the way an index for each
    // reference column a list comes back through.
    let along = |refs: &[String], lists: bool, out: &mut Vec<Advice>| -> Option<&Model> {
        let mut owner = m;
        for seg in refs {
            let Some(FieldType::Ref { target }) = owner.fields.get(seg).map(|f| &f.ty) else {
                return None;
            };
            let led = |ix: &Vec<String>| {
                ix.first() == Some(seg)
                    || (tenant_field(owner).as_ref() == ix.first() && ix.get(1) == Some(seg))
            };
            if lists && !existing(owner).iter().any(led) && !finds(by, owner, seg) {
                out.push(Advice {
                    model: owner.name.clone(),
                    fields: vec![seg.clone()],
                    reason: format!(
                        "{rule} of {} follows `{}.{seg}`, so lists come back through it",
                        m.name, owner.name
                    ),
                    has: None,
                    declarable: !owner.join,
                });
            }
            owner = &by.schema.models[target];
        }
        Some(owner)
    };
    match p {
        Pred::And { args } | Pred::Or { args } => {
            args.iter().for_each(|a| visit(by, m, what, lists, a, out))
        }
        Pred::Not { arg } => visit(by, m, what, lists, arg, out),
        Pred::Cmp { lhs, rhs, .. } => {
            for (a, b) in [(lhs, rhs), (rhs, lhs)] {
                // Past a reference only a comparison with the caller is
                // listed from the other end; any other is checked per row.
                if let (Term::Field { path }, false) = (a, matches!(b, Term::Field { .. })) {
                    let (last, refs) = path.0.split_last().expect("non-empty path");
                    if refs.is_empty() {
                        compared(m, last, out);
                    } else if crate::sql::callers(b) {
                        if let Some(o) = along(refs, lists, out) {
                            compared(o, last, out);
                        }
                    }
                }
            }
        }
        Pred::InList {
            term: Term::Field { path },
            ..
        } if path.0.len() == 1 => compared(m, &path.0[0], out),
        Pred::In { elem, coll } => {
            let lists = lists && crate::sql::callers(elem);
            // Follow the references to the record that owns the list.
            let (last, prefix) = coll.0.split_last().expect("non-empty path");
            let Some(owner) = along(prefix, lists, out) else {
                return;
            };
            let Some(FieldType::Many {
                through,
                self_column,
                target_column,
                ..
            }) = owner.fields.get(last).map(|f| &f.ty)
            else {
                return;
            };
            let t = &by.schema.models[through];
            // A generated join table has its indexes, by either end.
            if t.join {
                return;
            }
            let by_column = |c: &str| {
                t.fields
                    .values()
                    .find(|f| f.column == c)
                    .map(|f| f.name.clone())
            };
            if let (Some(a), Some(b)) = (by_column(self_column), by_column(target_column)) {
                let by_caller = vec![b.clone(), a.clone()];
                let checked = |x: &[String]| x.starts_with(&by_caller);
                if !lists
                    && (existing(t).iter().any(|ix| checked(ix))
                        || out.iter().any(|x| x.model == t.name && checked(&x.fields)))
                {
                    return;
                }
                out.push(Advice {
                    model: t.name.clone(),
                    fields: match lists {
                        true => by_caller,
                        false => vec![a, b.clone()],
                    },
                    reason: format!(
                        "{rule} of {} checks membership in {}.{last}{}",
                        m.name,
                        owner.name,
                        match lists {
                            true => ", and lists start from the caller's",
                            false => "",
                        }
                    ),
                    has: leading_with(t, &b),
                    declarable: true,
                });
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advises_the_indexes_the_rules_use() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let s = crate::project::load(&dir).unwrap().schema.unwrap();
        let a = advise(&s, Dialect::Postgres);
        let has = |m: &str, f: &[&str]| a.iter().any(|x| x.model == m && x.fields == f);
        assert!(has("Project", &["workspace", "owner"]), "{a:#?}");
        assert!(has("ProjectMember", &["user", "project"]), "{a:#?}");
        // Declared already (@indexes("status")) or a key: not advised.
        assert!(!a
            .iter()
            .any(|x| x.fields.first().map(String::as_str) == Some("id")));
        assert!(
            a.iter().all(|x| x.declarable),
            "ProjectMember is declared with @through"
        );
    }

    fn advice(model: &str, rules: &str) -> Vec<Advice> {
        advised(model, rules, Dialect::Sqlite)
    }

    fn advised(model: &str, rules: &str, d: Dialect) -> Vec<Advice> {
        let source = |name: &str, text: String| crate::Source {
            name: name.into(),
            text,
        };
        let c = crate::schema::compile_for(
            &[
                source(
                    "schema/app.cedarschema",
                    format!("@tenant entity Shop {{ name: String, @creator admin: Role, member: Role }};\n{model}"),
                ),
                source("schema/app.cedar", rules.into()),
            ],
            crate::Runtime::Atom,
        );
        advise(
            &c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics)),
            d,
        )
    }

    #[test]
    fn says_when_many_permits_ask_for_the_same_of_the_record() {
        let model =
            "entity Item in [Shop] { shop: Shop, owner: Human, open?: Bool, handler?: Human };
            action \"publish\" appliesTo { principal: [Human], resource: [Item] };";
        let open = "resource has open && resource.open";
        let permit = |action: &str, when: &str| {
            format!("permit (principal, action == Action::\"{action}\", resource is Item) when {{ {when} }};\n")
        };
        let rules = [
            permit(
                "read",
                &format!(
                    "resource.owner == principal || (principal in resource.shop.member && {open})"
                ),
            ),
            permit(
                "update.owner",
                &format!("principal in resource.shop.admin && {open}"),
            ),
            permit(
                "publish",
                &format!("principal in resource.shop.admin && ({open})"),
            ),
            // Who handles it is about the caller, however often it is asked.
            ["read", "update", "publish", "delete"]
                .map(|a| permit(a, "resource has handler && resource.handler == principal"))
                .concat(),
        ]
        .concat();
        let of = |rules: &str| {
            let source = |name: &str, text: String| crate::Source {
                name: name.into(),
                text,
            };
            let c = crate::schema::compile_for(
                &[
                    source("schema/app.cedarschema", format!("@tenant entity Shop {{ name: String, @creator admin: Role, member: Role }};\n{model}")),
                    source("schema/app.cedar", rules.into()),
                ],
                crate::Runtime::Atom,
            );
            repeated(&c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics)))
        };
        assert_eq!(of(&rules), [], "three are no pattern");
        let shared = format!(
            "@grant(\"viewer\") permit (principal in ?principal, action == Action::\"read\", resource is Item in ?resource) when {{ {open} }};"
        );
        let found = of(&format!("{rules}{shared}"));
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(
            found[0].condition,
            "resource has open && resource.open == true"
        );
        assert_eq!(found[0].permits.len(), 4);
        // The rule it offers compiles, beside the others.
        let forbid = &found[0].forbid;
        assert_eq!(
            forbid,
            "forbid (principal, action in [Action::\"publish\", Action::\"read\", Action::\"update.owner\"], resource is Item) unless { resource has open && resource.open == true };"
        );
        of(&format!("{rules}{shared}{forbid}"));
    }

    /// What is offered means what the permits say, whatever they compare; or
    /// nothing is offered.
    #[test]
    fn offers_a_rule_that_means_the_same() {
        let models = "@tenant entity Shop { name: String, admin: Role };
            entity Status enum [\"open\", \"shut\", \"held\"];
            entity Folder in [Shop] { shop: Shop, open: Bool, status: Status };
            entity Item in [Shop] { shop: Shop, status: Status, folder?: Folder, budget: Long, used: Long, held: Long, code: String };";
        let of = |rules: &str| {
            let source = |name: &str, text: &str| crate::Source {
                name: name.into(),
                text: text.into(),
            };
            let c = crate::schema::compile_for(
                &[
                    source("schema/app.cedarschema", models),
                    source("schema/app.cedar", rules),
                ],
                crate::Runtime::Atom,
            );
            c.schema
                .unwrap_or_else(|| panic!("{rules}: {:?}", c.diagnostics))
        };
        // Three permits ask for it and something else, one for it alone.
        let permits = |condition: &str| {
            let of = |action: &str, when: String| {
                format!("permit (principal, action == Action::\"{action}\", resource is Item) when {{ {when} }};\n")
            };
            let mut all = of("read", condition.to_string());
            for action in ["create", "update", "delete"] {
                all += &of(
                    action,
                    format!("principal in resource.shop.admin && ({condition})"),
                );
            }
            all
        };
        for (condition, written) in [
            (
                "resource.budget - (resource.used + resource.held) > 0",
                "resource.budget - (resource.used + resource.held) > 0",
            ),
            (
                "resource.budget - (resource.used - resource.held) > 0",
                "resource.budget - (resource.used - resource.held) > 0",
            ),
            (
                "resource.budget - resource.used + resource.held > 0",
                "resource.budget - resource.used + resource.held > 0",
            ),
            (
                "resource.status == Status::\"open\"",
                "resource.status == Status::\"open\"",
            ),
            (
                "Status::\"shut\" != resource.status",
                "Status::\"shut\" != resource.status",
            ),
            (
                "[Status::\"open\", Status::\"held\"].contains(resource.status)",
                "[Status::\"open\", Status::\"held\"].contains(resource.status)",
            ),
            (
                "resource has folder && resource.folder.open",
                "resource has folder && resource.folder.open == true",
            ),
            (
                "resource has folder && !(resource.folder.status == Status::\"shut\")",
                "resource has folder && !(resource.folder.status == Status::\"shut\")",
            ),
            (
                r#"resource.code != "a \"b\" \\ c""#,
                r#"resource.code != "a \"b\" \\ c""#,
            ),
            (
                "resource.budget > 0 || resource.status == Status::\"open\"",
                "(resource.budget > 0 || resource.status == Status::\"open\")",
            ),
        ] {
            let rules = permits(condition);
            let found = repeated(&of(&rules));
            assert_eq!(found.len(), 1, "{condition}: {found:#?}");
            assert_eq!(found[0].condition, written);
            assert_eq!(found[0].permits.len(), 4, "{condition}");
            of(&format!("{rules}{}", found[0].forbid));
        }
        // What opens a record to more people asks nothing of the others.
        let public = "principal in resource.shop.admin || resource.status == Status::\"open\"";
        assert_eq!(repeated(&of(&permits(public))), []);
        // Nor is a guard alone a condition to share.
        let has = "principal in resource.shop.admin && resource has folder";
        assert_eq!(repeated(&of(&permits(has))), []);
    }

    fn schema(models: &str) -> Schema {
        let source = |name: &str, text: String| crate::Source {
            name: name.into(),
            text,
        };
        let shop = "@tenant entity Shop { name: String, admin: Role };";
        let sources = [
            source("schema/app.cedarschema", format!("{shop}\n{models}")),
            source("schema/app.cedar", String::new()),
        ];
        let c = crate::schema::compile_for(&sources, crate::Runtime::Atom);
        c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics))
    }

    /// Each reference that wants an index, and whether a list does too.
    fn wanted(models: &str, d: Dialect) -> Vec<(String, bool)> {
        let all = references(&schema(models), d).into_iter();
        all.map(|a| {
            let lists = a.reason.contains("a list");
            (format!("{}.{}", a.model, a.fields[0]), lists)
        })
        .collect()
    }

    #[test]
    fn a_reference_that_nothing_finds_wants_an_index() {
        let of = |ix: &str, on: &str| {
            let note = format!(
                "entity Item in [Shop] {{ shop: Shop }};
                 {ix} entity Note in [Shop] {{ shop: Shop, {on} item: Item, by: Human }};"
            );
            let all = wanted(&note, Dialect::Sqlite);
            assert_eq!(all, wanted(&note, Dialect::Postgres), "{ix}");
            all
        };
        let both = |f: &str| (format!("Note.{f}"), true);
        assert_eq!(of("", ""), [both("by"), both("item")]);
        // One that goes with its item has an index of Proton's own.
        assert_eq!(of("", "@on_delete(\"cascade\")"), [both("by")]);
        // The key to an item holds the shop, that to a person does not.
        assert_eq!(
            of("@indexes(\"shop, item; shop, by\")", ""),
            [("Note.by".to_string(), false)]
        );
        for ix in [
            "@indexes(\"item; by\")",
            "@unique(\"item, by\") @indexes(\"by, item\")",
        ] {
            assert!(of(ix, "").is_empty(), "{ix}");
        }
        // Second in an index, it is not found by it.
        assert_eq!(of("@indexes(\"item, by\")", ""), [both("by")]);
    }

    /// What keeps records from overlapping looks them up by an index too, of
    /// another kind in each database.
    #[test]
    fn a_rule_against_overlaps_finds_its_reference() {
        let of = |unless: &str, d| {
            let slot = format!(
                "entity Room in [Shop] {{ shop: Shop }};
                 @check(\"a < b\") @no_overlap(\"room, a, b{unless}\")
                 entity Slot in [Shop] {{ shop: Shop, room: Room, a: Long, b: Long, gone?: Long }};"
            );
            wanted(&slot, d).len()
        };
        assert_eq!(of("", Dialect::Sqlite), 0);
        assert_eq!(of("", Dialect::Postgres), 0);
        // PostgreSQL's holds only some of the records then.
        assert_eq!(of(" unless gone", Dialect::Sqlite), 0);
        assert_eq!(of(" unless gone", Dialect::Postgres), 1);
    }

    /// The rules want no index either where Proton makes one of its own.
    #[test]
    fn a_rule_is_served_by_the_indexes_proton_makes() {
        let of = |slot: &str, on: &str, rule: &str| {
            let models = format!(
                "@indexes(\"shop, owner\") entity Room in [Shop] {{ shop: Shop, owner: Human }};
                 @check(\"a < b\") {slot} entity Slot in [Shop] {{ shop: Shop, {on} room: Room, by: Human, a: Long, b: Long }};"
            );
            let rule = format!("permit (principal, action == Action::\"read\", resource is Slot) when {{ {rule} == principal }};");
            [Dialect::Sqlite, Dialect::Postgres].map(|d| advised(&models, &rule, d).len())
        };
        let (through, own) = ("resource.room.owner", "resource.by");
        assert_eq!(of("", "", through), [1, 1]);
        assert_eq!(of("@no_overlap(\"room, a, b\")", "", through), [0, 0]);
        assert_eq!(of("", "@on_delete(\"cascade\")", through), [0, 0]);
        assert_eq!(of("", "", own), [1, 1]);
        assert_eq!(of("@no_overlap(\"by, a, b\")", "", own), [0, 0]);
    }

    /// `@indexes` is refused on a built-in, so none is advised there.
    #[test]
    fn nothing_is_advised_that_cannot_be_written() {
        let models = "entity Human { supervisor?: Human };";
        assert!(wanted(models, Dialect::Sqlite).is_empty());
        let rule = "permit (principal, action == Action::\"read\", resource is Human) when { resource has supervisor && resource.supervisor == principal };";
        assert_eq!(advice(models, rule), []);
    }

    #[test]
    fn an_index_that_another_starts_with_can_go() {
        let of = |ix: &str| -> Vec<(String, String)> {
            let s = schema(&format!(
                "{ix} entity Note in [Shop] {{ shop: Shop, by: Human, made: Long }};"
            ));
            let all = covered(&s).into_iter();
            all.map(|c| (c.fields.join(", "), c.by.join(", ")))
                .collect()
        };
        let pair = |a: &str, b: &str| vec![(a.to_string(), b.to_string())];
        assert_eq!(of("@indexes(\"by; by, made\")"), pair("by", "by, made"));
        for ix in ["by", "by, made"] {
            let found = of(&format!("@unique(\"by, made\") @indexes(\"{ix}\")"));
            assert_eq!(found, pair(ix, "by, made"));
        }
        assert!(of("@indexes(\"made; by, made\")").is_empty());
    }

    /// A list reads the records of one person in order as well by the key as
    /// by the index that is advised to go.
    #[test]
    fn a_unique_key_orders_as_an_index_does() {
        for ix in ["@indexes(\"by, made\")", "@unique(\"by, made\")"] {
            let s = schema(&format!(
                "{ix} entity Note in [Shop] {{ shop: Shop, by: Human, made: Long }};"
            ));
            let m = &s.models["Note"];
            assert!(orders_held(m, "by", Some("made")), "{ix}");
            assert!(!orders_held(m, "made", Some("by")), "{ix}");
        }
    }

    const READ: &str =
        "permit (principal, action == Action::\"read\", resource is Item) when { resource.owner == principal };";

    #[test]
    fn says_when_an_index_on_the_field_alone_is_there() {
        let item = |ix: &str| format!("{ix} entity Item in [Shop] {{ shop: Shop, owner: Human }};");
        let bare = advice(&item(""), READ);
        assert_eq!(bare.len(), 1, "{bare:#?}");
        assert_eq!(
            (&bare[0].fields[..], &bare[0].has),
            (&["shop".to_string(), "owner".into()][..], &None)
        );
        let alone = advice(&item("@indexes(\"owner\")"), READ);
        assert_eq!(alone[0].has, Some(vec!["owner".to_string()]));
        assert!(advice(&item("@indexes(\"shop, owner\")"), READ).is_empty());
    }

    #[test]
    fn a_list_through_a_reference_wants_the_reference_indexed() {
        let models = |ix: &str| {
            format!(
                "@indexes(\"shop, owner\") entity Order in [Shop] {{ shop: Shop, owner: Human }};
                 {ix} entity Line in [Shop] {{ shop: Shop, order: Order }};"
            )
        };
        let rule = "permit (principal, action == Action::\"read\", resource is Line) when { resource.order.owner == principal };";
        let a = advice(&models(""), rule);
        assert_eq!(a.len(), 1, "{a:#?}");
        assert_eq!(
            (&a[0].model[..], &a[0].fields[..]),
            ("Line", &["order".to_string()][..])
        );
        for ix in ["@indexes(\"order\")", "@indexes(\"shop, order\")"] {
            assert!(advice(&models(ix), rule).is_empty(), "{ix}");
        }
        // Compared with a value, the path is checked per row: no advice.
        let listed = rule.replace(
            "principal }",
            "principal && resource.order.shop.name == \"x\" }",
        );
        assert_eq!(advice(&models(""), &listed).len(), 1);
        // Asked about one record, the path is followed from it: no advice.
        assert!(advice(&models(""), &rule.replace("\"read\"", "\"update\"")).is_empty());
    }

    #[test]
    fn a_list_by_membership_wants_the_caller_first() {
        let models = |ix: &str| {
            format!(
                "entity Item in [Shop] {{ shop: Shop, @through(\"Share\") sharers: Set<Human> }};
                 {ix} entity Share {{ item: Item, user: Human }};"
            )
        };
        let read = "permit (principal is Human, action == Action::\"read\", resource is Item) when { resource.sharers.contains(principal) };";
        let update = read.replace("\"read\"", "\"update\"");
        let fields = |ix: &str, rules: &str| -> Vec<Vec<String>> {
            advice(&models(ix), rules)
                .into_iter()
                .map(|a| a.fields)
                .collect()
        };
        let row = models("").replace("shop: Shop,", "shop: Shop, owner: Human,");
        let owner = read.replace("contains(principal)", "contains(resource.owner)");
        let suggestions = advice(&row, &owner);
        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].fields, ["item", "user"]);
        assert!(!suggestions[0].reason.contains("caller"));
        let generated = "entity Item in [Shop] { shop: Shop, sharers: Set<Human> };";
        assert!(advice(generated, read).is_empty());
        let by_item = "@indexes(\"item, user\")";
        let by_user = "@indexes(\"user, item\")";
        for ix in ["", by_item] {
            // One index, for the lists and the checks.
            let both = format!("{read}\n{update}");
            assert_eq!(fields(ix, &both), [["user", "item"]], "{ix}");
        }
        assert!(fields(by_user, read).is_empty());
        // Asked about one record, either order does.
        assert_eq!(fields("", &update), [["item", "user"]]);
        for ix in [by_item, by_user] {
            assert!(fields(ix, &update).is_empty(), "{ix}");
        }
    }

    #[test]
    fn a_searched_name_wants_an_index() {
        let source = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let of = |model: &str| {
            let schema = format!("@tenant entity Shop {{ name: String, admin: Role }};\n{model}");
            let sources = [
                source("schema/app.cedarschema", &schema),
                source("schema/app.cedar", ""),
            ];
            let c = crate::schema::compile_for(&sources, crate::Runtime::Atom);
            let s = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
            let ddl = crate::sql::ddl(&s, crate::sql::Dialect::Postgres);
            let human = unindexed_names(&s).iter().any(|m| m == "Human");
            (human, ddl.contains("human_name_search"))
        };
        assert_eq!(of(""), (true, false));
        assert_eq!(of("entity Human { @search name: String };"), (false, true));
        // Another model's search reaches it, which gives it an index too.
        let afar = "@search(\"owner.name\") entity Item in [Shop] { shop: Shop, owner: Human };";
        assert_eq!(of(afar), (false, true));
    }

    #[test]
    fn a_rule_asked_about_one_record_wants_no_index_on_it() {
        let rules = READ.replace("\"read\"", "\"update\"");
        let a = advice(
            "entity Item in [Shop] { shop: Shop, owner: Human };",
            &rules,
        );
        assert!(a.is_empty(), "{a:#?}");
    }
}

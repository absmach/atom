//! A counterexample kept as a test: its records go to the fixtures of
//! `access.tests.toml`, and its request becomes a case that expects the
//! opposite of what the rules now say. The case fails until they are fixed.

use crate::CLI;
use crate::{checks, kept};
use anyhow::{bail, Context, Result};
use proton_core::cases::{Case, Suite};
use proton_core::eval::{Ent, Grant, Record, Request, Val, World};
use proton_core::policy::Target;
use proton_core::project::{self, Project};
use proton_core::schema::{FieldType, Model, Scalar, Scope};
use proton_core::verify::{Finding, Replay, Status};
use proton_core::Schema;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, Value};

const FILE: &str = "access.tests.toml";

#[derive(Debug, Serialize)]
pub struct Kept {
    pub file: &'static str,
    pub case: Case,
}

/// Keep the example of the check called `id`, one of `findings` about `p`.
pub fn keep(p: &Project, findings: &[Finding], id: &str) -> Result<Kept> {
    let schema = p.schema.as_ref().context("the project has problems")?;
    let Some(f) = findings.iter().find(|f| f.id == id) else {
        let of = findings.iter().filter(|f| asked(f).is_ok());
        let of: Vec<&str> = of.map(|f| f.id.as_str()).collect();
        match of.is_empty() {
            true => bail!("no check is called `{id}`, and none has an example to keep"),
            false => bail!("no check is called `{id}`; to keep: {}", of.join(", ")),
        }
    };
    let (step, req, world) = asked(f)?;

    let path = p.root.join(FILE);
    let was = path.exists().then(|| fs::read_to_string(&path));
    let was = was.transpose()?;
    let old = match &was {
        Some(_) => p.suite.clone().with_context(|| checks::why_no_cases(p))?,
        None => Suite {
            now: req.now,
            ..Suite::default()
        },
    };
    let mut doc: DocumentMut = was.as_deref().unwrap_or_default().parse()?;
    if was.is_none() && req.now != 0 {
        doc["now"] = toml_edit::value(req.now);
    }

    let mut example = Example::new(schema, &old, req, world);
    let record = example.ent(&step.record);
    let caller = example.ent(&req.caller);
    let tenant = req.tenant.map(|t| example.tenant(t));
    example.complete(req);
    let (field, action, custom) = match &step.target {
        Target::Action(a) => (None, a.as_str(), None),
        Target::Field(f, a) => (Some(f.clone()), a.as_action().as_str(), None),
        Target::Custom(n) => (None, n.as_str(), Some(n.clone())),
    };
    let mut row = Table::new();
    row["caller"] = toml_edit::value(principal(schema, &caller));
    if let Some(t) = tenant {
        row["tenant"] = toml_edit::value(t);
    }
    row["model"] = toml_edit::value(&record.model);
    row["id"] = toml_edit::value(record.id);
    row["action"] = toml_edit::value(action);
    if let Some(f) = &field {
        row["field"] = toml_edit::value(f);
    }
    if !req.platform_roles.is_empty() {
        row["platform_roles"] = toml_edit::value(Array::from_iter(&req.platform_roles));
    }
    if !req.context.is_empty() {
        row["context"] = toml_edit::value(InlineTable::from_iter(&req.context));
    }
    row["expect"] = toml_edit::value(!step.expected);
    row["why"] = toml_edit::value(&f.title);
    example.write(&mut doc)?;
    let all = doc.entry("case");
    let all = all.or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
    let all = all.as_array_of_tables_mut();
    all.context("`case` in access.tests.toml is not a list of [[case]]")?
        .push(row);
    let text = doc.to_string();

    // What it would say is run first: the file stays as it is when the
    // example does not survive on real tables, or changes another test.
    let suite = project::suite(&p.root, schema, &text).map_err(|d| {
        let d: Vec<String> = d.iter().map(|d| d.message.clone()).collect();
        anyhow::anyhow!("the example cannot be told as a test: {}", d.join("; "))
    })?;
    let case = suite.cases.last().context("the case was written")?.clone();
    debug_assert_eq!(case.custom, custom);
    let before = checks::cases(&p.root, schema, old);
    let after = checks::cases(&p.root, schema, suite);
    if let (None, Some(e)) = (&before.sql_error, &after.sql_error) {
        bail!("the tables do not take the records of this example: {e}");
    }
    let last = after.results.last().context("the case was run")?;
    if last.decision.allowed != step.expected {
        bail!(
            "with fixtures the rules decide this example otherwise, so it would be no test of it; \
             that is so where it hangs on the time (`now` in {FILE} is one for all cases)"
        );
    }
    if after.failing() != before.failing() + 1 {
        bail!("the records of this example would change what another test finds");
    }
    kept::swap(&path, FILE, &text, was.as_deref())?;
    Ok(Kept { file: FILE, case })
}

/// The one request that the example of `f` is about.
fn asked(f: &Finding) -> Result<(&Replay, &Request, &World)> {
    if f.status != Status::Refuted {
        bail!("`{}` holds: there is nothing to keep", f.id);
    }
    let Some(cx) = &f.counterexample else {
        bail!("`{}` has no example: {}", f.id, f.message);
    };
    let steps: Vec<&Replay> = cx.steps.iter().filter(|s| !s.schema_old).collect();
    match steps[..] {
        [s] if !s.after && !s.made && !s.subset => Ok((s, &cx.decoded.req, &cx.decoded.world)),
        _ => bail!(
            "the example of `{}` is about more than one decision, which no single case says; \
             `{CLI} prove` tries it at each run",
            f.id
        ),
    }
}

fn principal(schema: &Schema, e: &Ent) -> String {
    let kind = schema.models.get(&e.model);
    let kind = kind.and_then(|m| m.principal.as_ref());
    format!("{}:{}", kind.map_or("user", |k| k.as_str()), e.id)
}

/// The records of an example, under ids that the fixtures do not have.
struct Example<'a> {
    schema: &'a Schema,
    /// What to add to a time, for it to be as far from the tests' `now`.
    later: i64,
    first: i64,
    ids: BTreeMap<Ent, i64>,
    records: BTreeMap<Ent, Record>,
    grants: Vec<Grant>,
}

impl<'a> Example<'a> {
    fn new(schema: &'a Schema, old: &Suite, req: &Request, world: &World) -> Self {
        let taken = old.world.records.values().flat_map(|r| r.keys());
        let mut out = Example {
            schema,
            later: old.now.saturating_sub(req.now),
            first: taken.max().map_or(1, |m| m + 1),
            ids: BTreeMap::new(),
            records: BTreeMap::new(),
            grants: Vec::new(),
        };
        for (model, rows) in &world.records {
            for (id, record) in rows {
                let e = out.ent(&Ent {
                    model: model.clone(),
                    id: *id,
                });
                let fields = &schema.models[model].fields;
                let record = record.iter().map(|(k, v)| {
                    let v = out.val(fields.get(k).map(|f| &f.ty), v);
                    (k.clone(), v)
                });
                let record = record.collect();
                out.records.insert(e, record);
            }
        }
        for g in &world.grants {
            let role = Ent {
                model: "GrantRole".into(),
                id: g.role.unwrap_or_default(),
            };
            let g = Grant {
                grant: g.grant.clone(),
                role: g.role.map(|_| out.ent(&role).id),
                principal: out.ent(&g.principal),
                resource: out.ent(&g.resource),
                expires: g.expires.map(|t| t.saturating_add(out.later)),
            };
            out.grants.push(g);
        }
        out
    }

    fn ent(&mut self, e: &Ent) -> Ent {
        // One number for all models: Atom keeps every kind of caller in one table.
        let next = self.ids.len() as i64;
        let id = *self.ids.entry(e.clone()).or_insert(self.first + next);
        Ent {
            model: e.model.clone(),
            id,
        }
    }

    /// A record that the example does not have.
    fn another(&mut self, model: &str) -> Ent {
        let of = self.ids.keys().filter(|e| e.model == model);
        let id = of.map(|e| e.id).max().map_or(0, |id| id.saturating_add(1));
        let model = model.into();
        self.ent(&Ent { model, id })
    }

    fn tenant(&mut self, id: i64) -> i64 {
        match self.schema.tenant.clone() {
            Some(model) => self.ent(&Ent { model, id }).id,
            None => id,
        }
    }

    fn val(&mut self, ty: Option<&FieldType>, v: &Val) -> Val {
        match (ty, v) {
            (Some(FieldType::Ref { target }), Val::Int(id)) => {
                let model = target.clone();
                Val::Int(self.ent(&Ent { model, id: *id }).id)
            }
            (
                Some(FieldType::Scalar {
                    scalar: Scalar::Timestamp,
                }),
                Val::Int(t),
            ) => Val::Int(t.saturating_add(self.later)),
            (_, Val::Ent(e)) => Val::Ent(self.ent(e)),
            (_, Val::List(of)) => Val::List(of.iter().map(|e| self.ent(e)).collect()),
            _ => v.clone(),
        }
    }

    /// The caller, their membership, and whatever a reference of a record
    /// needs, which the solver leaves out where it does not matter.
    fn complete(&mut self, req: &Request) {
        let caller = self.ent(&req.caller);
        let tenant = req.tenant.map(|t| self.tenant(t));
        self.records.entry(caller.clone()).or_default();
        if let (Some(id), Some(model)) = (tenant, self.schema.tenant.clone()) {
            self.records.entry(Ent { model, id }).or_default();
        }
        let members = self.schema.models.values().find(|m| m.membership);
        if let (true, Some(t), Some(m)) = (req.member, tenant, members) {
            let Scope::Tenant { field } = &m.scope else {
                return;
            };
            let mine = |r: &Record| {
                r.get(field) == Some(&Val::Int(t))
                    && r.get("principal") == Some(&Val::Ent(caller.clone()))
            };
            let there = self
                .records
                .iter()
                .any(|(e, r)| e.model == m.name && mine(r));
            if !there {
                let e = self.another(&m.name);
                let roles = Val::Roles(req.roles.iter().cloned().collect());
                let row = [
                    (field.clone(), Val::Int(t)),
                    ("principal".into(), Val::Ent(caller.clone())),
                    ("roles".into(), roles),
                ];
                self.records.insert(e, row.into());
            }
        }
        let mut done = BTreeSet::new();
        while let Some(e) = self.records.keys().find(|e| !done.contains(*e)).cloned() {
            done.insert(e.clone());
            let m = &self.schema.models[&e.model];
            for f in m.fields.values() {
                let v = self.records[&e].get(&f.name).cloned();
                let to = match (&f.ty, v) {
                    (FieldType::Ref { target }, Some(Val::Int(id))) => Some(Ent {
                        model: target.clone(),
                        id,
                    }),
                    (_, Some(Val::Ent(to))) => Some(to),
                    (_, Some(Val::List(of))) => {
                        for to in of {
                            self.records.entry(to).or_default();
                        }
                        None
                    }
                    (ty, None) if !f.optional && !f.implicit => {
                        self.stand_in(m, ty, &caller, tenant)
                    }
                    _ => None,
                };
                let Some(to) = to else { continue };
                let v = match f.ty {
                    FieldType::Ref { .. } => Val::Int(to.id),
                    _ => Val::Ent(to.clone()),
                };
                let record = self.records.get_mut(&e).expect("it is one of them");
                record.insert(f.name.clone(), v);
                self.records.entry(to).or_default();
            }
        }
        for g in self.grants.clone() {
            self.records.entry(g.principal).or_default();
            self.records.entry(g.resource).or_default();
        }
    }

    /// Something for a reference that has to lead somewhere: the tenant of
    /// the request, the caller, or a record there is.
    fn stand_in(
        &mut self,
        m: &Model,
        ty: &FieldType,
        caller: &Ent,
        tenant: Option<i64>,
    ) -> Option<Ent> {
        match ty {
            FieldType::PrincipalRef => Some(caller.clone()),
            FieldType::Ref { target } => {
                if let (true, Some(id)) = (self.schema.tenant.as_ref() == Some(target), tenant) {
                    let model = target.clone();
                    return Some(Ent { model, id });
                }
                let there = self.records.keys().find(|e| e.model == *target);
                // One of its own kind would have to lead on to another.
                match there.cloned() {
                    None if *target != m.name => Some(self.another(target)),
                    there => there,
                }
            }
            _ => None,
        }
    }

    fn write(&self, doc: &mut DocumentMut) -> Result<()> {
        for (e, record) in &self.records {
            let fields = &self.schema.models[&e.model].fields;
            let mut row = InlineTable::new();
            row.insert("id", e.id.into());
            for (k, v) in record {
                let v: Value = match v {
                    Val::Null => continue,
                    Val::Bool(b) => (*b).into(),
                    Val::Int(i) => (*i).into(),
                    Val::Str(s) => s.into(),
                    Val::Ent(e) => principal(self.schema, e).into(),
                    Val::List(of) => Array::from_iter(of.iter().map(|e| e.id)).into(),
                    Val::Roles(of) => Array::from_iter(of).into(),
                };
                if fields.contains_key(k) {
                    row.insert(k, v);
                }
            }
            let all = doc.entry("fixtures").or_insert(Item::Table(Table::new()));
            let all = all.as_table_like_mut().context("`fixtures` is no table")?;
            let of = all
                .entry(&e.model)
                .or_insert(toml_edit::value(Array::new()));
            push(of, row).with_context(|| format!("fixtures.{} is no list", e.model))?;
        }
        for g in &self.grants {
            let mut row = Table::new();
            if let Some(name) = &g.grant {
                row["grant"] = toml_edit::value(name);
            }
            if let Some(role) = g.role {
                row["role"] = toml_edit::value(role);
            }
            row["principal"] = toml_edit::value(principal(self.schema, &g.principal));
            row["resource"] = toml_edit::value(format!("{}:{}", g.resource.model, g.resource.id));
            if let Some(t) = g.expires {
                row["expires"] = toml_edit::value(t);
            }
            let all = doc.entry("grant");
            let all = all.or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
            let all = all
                .as_array_of_tables_mut()
                .context("`grant` is no list of [[grant]]")?;
            all.push(row);
        }
        Ok(())
    }
}

/// `row` at the end of a list, each on a line of its own, however the file
/// writes lists.
fn push(list: &mut Item, row: InlineTable) -> Option<()> {
    if let Some(tables) = list.as_array_of_tables_mut() {
        tables.push(row.into_table());
        return Some(());
    }
    let list = list.as_array_mut()?;
    let mut row = Value::from(row);
    row.decor_mut().set_prefix("\n  ");
    // What follows the last comma, such as a comment, stays before the row.
    if list.trailing_comma() {
        let before = list
            .trailing()
            .as_str()
            .unwrap_or("")
            .trim_end()
            .to_string();
        row.decor_mut().set_prefix(format!("{before}\n  "));
    }
    list.push_formatted(row);
    list.set_trailing_comma(true);
    list.set_trailing("\n");
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proton_core::verify::Verifier;
    use proton_z3::Z3;
    use std::path::{Path, PathBuf};

    fn project(name: &str, from: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proton-keep-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(from);
        for sub in ["", "schema", "seeds"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
            for e in fs::read_dir(from.join(sub)).into_iter().flatten().flatten() {
                if e.path().is_file() {
                    fs::copy(e.path(), dir.join(sub).join(e.file_name())).unwrap();
                }
            }
        }
        dir
    }

    fn failed(dir: &Path) -> Vec<Case> {
        let p = project::load(dir).unwrap();
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
        let run = checks::cases(dir, p.schema.as_ref().unwrap(), p.suite.clone().unwrap());
        assert_eq!(run.sql_error, None);
        let wrong = (0..run.results.len()).filter(|&i| !run.ok(i));
        wrong.map(|i| run.results[i].case.clone()).collect()
    }

    /// The app of the first guide: anybody in the team may change a note.
    #[test]
    fn an_example_becomes_a_test_that_fails_until_the_rule_is_right() {
        let dir = project("prove", "../examples/first-app");
        let file = dir.join("schema/access.cedar");
        let right = fs::read_to_string(&file).unwrap();
        let rule = "principal in resource.team.member && resource.author == principal };";
        assert!(right.contains(rule));
        let wrong = right.replace(rule, "principal in resource.team.member };");
        fs::write(&file, wrong).unwrap();
        let p = project::load(&dir).unwrap();
        let findings = checks::proofs(
            &Verifier::new(p.schema.as_ref().unwrap(), &Z3::default()),
            &p.props,
        );
        let ids: Vec<&str> = (findings.iter())
            .filter(|f| f.group == "property" && f.status == Status::Refuted)
            .map(|f| f.id.as_str())
            .collect();
        let before = failed(&dir).len();
        let k = keep(&p, &findings, ids[0]).unwrap();
        assert!(!k.case.expect && k.case.model == "Note");
        assert_eq!(failed(&dir).len(), before + 1);
        // What was there is still there, as it was written.
        let text = fs::read_to_string(dir.join(FILE)).unwrap();
        let was = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../examples/first-app")
                .join(FILE),
        );
        assert!(text.starts_with(was.unwrap().trim_end()), "{text}");
        // Kept twice, it is under other ids.
        let p = project::load(&dir).unwrap();
        keep(&p, &findings, ids[0]).unwrap();
        assert_eq!(failed(&dir).len(), before + 2);
        fs::write(&file, right).unwrap();
        assert_eq!(failed(&dir).len(), 0);
        let e = keep(&p, &findings, "nothing").unwrap_err().to_string();
        assert!(e.contains(ids[0]), "{e}");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Every example of the difference between two versions, in a file that
    /// lists its fixtures.
    #[test]
    fn a_change_of_access_becomes_a_test_that_wants_it_back() {
        let dir = project("diff", "examples/projects");
        let fixed = project("diff-fixed", "examples/projects-fixed");
        let (old, new) = (project::load(&fixed).unwrap(), project::load(&dir).unwrap());
        let findings = Verifier::new(new.schema.as_ref().unwrap(), &Z3::default())
            .diff(old.schema.as_ref().unwrap());
        let before = failed(&dir).len();
        let mut kept = 0;
        for f in findings.iter().filter(|f| f.status == Status::Refuted) {
            let p = project::load(&dir).unwrap();
            match keep(&p, &findings, &f.id) {
                Ok(_) => kept += 1,
                Err(e) => println!("{}: {e}", f.id),
            }
        }
        assert!(kept > 0);
        assert_eq!(failed(&dir).len(), before + kept);
        println!(
            "kept {kept}\n{}",
            fs::read_to_string(dir.join(FILE)).unwrap()
        );
        fs::remove_dir_all(&dir).unwrap();
        fs::remove_dir_all(&fixed).unwrap();
    }
}

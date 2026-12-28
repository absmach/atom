//! The statements Atom writes with, run on a random world of [`crate::fuzz`].
//! The filters are compared there by themselves; here they are where they act,
//! inside the `INSERT`, `UPDATE` and `DELETE` of [`proton_core::write`]. A
//! statement has to write exactly where the evaluator allows it, and the one
//! record it is about. Each write is undone, so every one starts from the same
//! records.

use crate::equivalence::Db;
use crate::fuzz::Rng;
use anyhow::{ensure, Result};
use proton_core::cases::{self, Suite};
use proton_core::contract::{AccessContext, Caller, Plan};
use proton_core::eval::{Ent, Evaluator, Record, Request, Val, World};
use proton_core::list::Value;
use proton_core::policy::{Action, FieldAction};
use proton_core::schema::{Field, FieldType, Model, Stamp};
use proton_core::write::{self, Values};
use proton_core::Schema;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// The id the evaluator knows a new record by.
const NEW: i64 = 1_000_000;

/// What the writes of one world came to.
#[derive(Default)]
pub struct Written {
    /// Statements run.
    pub run: usize,
    /// Of those, the ones that wrote.
    pub made: usize,
    /// Refused before any statement: a text without its field's pattern, a
    /// number beyond its limit, a record of Atom's own, a new one that a key
    /// of the tables would refuse.
    pub refused: usize,
    pub differ: Vec<WriteDiff>,
    /// By kind (`update`, `put`): how many were made, how many not, and how
    /// many undone for what they left.
    pub kinds: BTreeMap<String, [usize; 3]>,
}

/// A write the rules and the statement do not agree on.
#[derive(Clone, Debug, Serialize)]
pub struct WriteDiff {
    pub seed: u64,
    pub caller: String,
    pub tenant: Option<i64>,
    /// What was written, as `update Note#12 {"title": …}`.
    pub what: String,
    /// Whether the rules allow it.
    pub rules: bool,
    /// Whether the statement wrote it, and nothing else.
    pub written: bool,
    pub query: String,
}

/// A write to try, and whether the rules allow it.
struct Try {
    what: String,
    /// The record it is about; a new one has no id yet.
    id: Option<i64>,
    plan: Result<Plan, String>,
    allowed: bool,
    /// For an update or a change to a set that is allowed: the check of what it leaves, and whether
    /// the rules hold on that.
    then: Option<(Result<Plan, String>, bool)>,
}

/// Try writes of every caller of `suite`, in each tenant, on every record.
pub fn compare(db: &mut dyn Db, schema: &Schema, suite: &Suite, seed: u64) -> Result<Written> {
    let mut rng = Rng(seed ^ 0x5851_f42d_4c95_7f2d);
    let models: BTreeSet<&str> = suite.cases.iter().map(|c| c.model.as_str()).collect();
    let asking: BTreeSet<_> = suite.cases.iter().map(|c| (&c.caller, c.tenant)).collect();
    let platform = schema.platform_roles();
    let mut out = Written::default();
    for (caller, tenant) in asking {
        let Some(mut req) = cases::request(schema, &suite.world, caller, tenant, suite.now) else {
            continue;
        };
        let held = platform.iter().filter(|_| rng.chance(20));
        req.platform_roles = held.cloned().collect();
        let mut on = On {
            schema,
            world: &suite.world,
            ctx: context(&req, caller),
            req: &req,
            rng: &mut rng,
            db,
        };
        for model in &models {
            let m = &schema.models[*model];
            let Some(records) = suite.world.records.get(*model) else {
                continue;
            };
            for id in records.keys() {
                let mut tries = vec![on.update(m, *id), on.delete(m, *id)];
                tries.extend(on.member(m, *id));
                for t in tries {
                    on.run(t, &mut out, seed, caller)?;
                }
            }
            for _ in 0..2 {
                let t = on.create(m);
                on.run(t, &mut out, seed, caller)?;
            }
        }
    }
    Ok(out)
}

/// `req` as Atom gives it to the statements.
fn context(req: &Request, caller: &str) -> AccessContext {
    AccessContext {
        caller: Caller {
            kind: caller.split(':').next().unwrap_or_default().into(),
            id: Value::Int(req.caller.id),
        },
        tenant: req.tenant.map(Value::Int),
        member: req.member,
        roles: req.roles.clone(),
        scopes: None,
        scoped_records: Vec::new(),
        now: req.now,
        clock: req.clock,
        platform_roles: req.platform_roles.clone(),
        context: Default::default(),
    }
}

struct On<'a> {
    schema: &'a Schema,
    world: &'a World,
    req: &'a Request,
    ctx: AccessContext,
    rng: &'a mut Rng,
    db: &'a mut dyn Db,
}

impl On<'_> {
    fn may(&self, world: &World, m: &Model, action: Action, id: i64) -> bool {
        let ev = Evaluator::new(self.schema, world, self.req);
        ev.decide(&m.name, action, id).allowed
    }

    fn may_set(&self, world: &World, m: &Model, field: &str, id: i64) -> bool {
        let ev = Evaluator::new(self.schema, world, self.req);
        ev.decide_field(&m.name, field, FieldAction::Update, id)
            .allowed
    }

    /// Atom's bootstrap configuration keeps this record.
    fn managed(&self, m: &Model, rec: &Record) -> bool {
        write::atoms_own(self.schema, m)
            && matches!(rec.get("managed_by"), Some(Val::Str(by)) if by == "config")
    }

    /// What `f` of `rec` may name, where a key of the tables holds the two
    /// records to one tenant. The test tables have no such keys.
    fn keyed(&self, m: &Model, f: &Field, rec: &Record) -> Option<Vec<Val>> {
        let theirs = self.schema.tied_by_key(m, f)?;
        let FieldType::Ref { target } = &f.ty else {
            return None;
        };
        let own = self.schema.tenant_field(m).and_then(|f| rec.get(f));
        let all = self.world.records.get(target).into_iter().flatten();
        let same = all.filter(|(_, named)| named.get(theirs) == own);
        Some(same.map(|(id, _)| Val::Int(*id)).collect())
    }

    /// The revision to send, and whether it is the one the record is at.
    fn read_before(&mut self, m: &Model, rec: &Record) -> (Option<i64>, bool) {
        let Some(f) = m.revision() else {
            return (None, true);
        };
        let at = match rec.get(&f.name) {
            Some(Val::Int(at)) => *at,
            _ => 1,
        };
        let stale = self.rng.chance(20);
        (Some(at + i64::from(stale)), !stale)
    }

    /// Up to two fields of `rec`, with what some record of the world has there,
    /// or another record of its tenant.
    fn drawn(&mut self, m: &Model, rec: &Record) -> Vec<(String, Option<Val>)> {
        let records = &self.world.records[&m.name];
        let donors: Vec<&Record> = records.values().collect();
        let tenant = self.schema.tenant_field(m);
        let fields: Vec<&Field> = (m.fields.values())
            .filter(|f| !f.implicit && f.stamp.is_none() && Some(f.name.as_str()) != tenant)
            .filter(|f| !matches!(f.ty, FieldType::Many { .. } | FieldType::Roles))
            .filter(|f| !write::kept(self.schema, m, f))
            .collect();
        let mut out: Vec<(String, Option<Val>)> = Vec::new();
        for _ in 0..self.rng.below(3) {
            let (Some(f), Some(donor)) = (self.rng.pick(&fields), self.rng.pick(&donors)) else {
                break;
            };
            let v = match self.keyed(m, f, rec) {
                Some(named) => self.rng.pick(&named).cloned(),
                None => donor.get(&f.name).cloned(),
            };
            if (v.is_some() || f.optional) && out.iter().all(|(name, _)| *name != f.name) {
                out.push((f.name.clone(), v));
            }
        }
        out
    }

    fn update(&mut self, m: &Model, id: i64) -> Try {
        let rec = &self.world.records[&m.name][&id];
        let changes = self.drawn(m, rec);
        let (read, current) = self.read_before(m, rec);
        let values = self.values(&changes);
        let filled = |f: &String| m.fields[f].once && rec.contains_key(f);
        let allowed = self.may(self.world, m, Action::Update, id)
            && (changes.iter()).all(|(f, _)| self.may_set(self.world, m, f, id) && !filled(f))
            && !self.managed(m, rec)
            && current;
        let (d, record) = (self.db.dialect(), Value::Int(id));
        let then = allowed.then(|| {
            let mut after = self.world.clone();
            let mut rec = rec.clone();
            for (f, v) in &changes {
                match v {
                    Some(v) => rec.insert(f.clone(), v.clone()),
                    None => rec.remove(f),
                };
            }
            stamp(m, &mut rec, Stamp::Updated, self.req.now);
            // Allowed, it was at the revision sent, and counts one on.
            if let Some((f, at)) = m.revision().zip(read) {
                rec.insert(f.name.clone(), Val::Int(at + 1));
            }
            after.insert(&m.name, id, rec);
            // Moved into another record, the rule of that field holds there too.
            let moved = changes.iter().filter(|(f, v)| {
                v.is_some()
                    && matches!(&m.fields[f].ty, FieldType::Ref { target }
                        if self.schema.models[target].principal.is_none())
            });
            let holds = self.may(&after, m, Action::Update, id)
                && moved.fold(true, |all, (f, _)| all && self.may_set(&after, m, f, id));
            let check =
                write::update_result_plan(self.schema, &m.name, &record, &values, &self.ctx, d);
            (check, holds)
        });
        Try {
            what: format!("update {}#{id} {changes:?}, at {read:?}", m.name),
            id: Some(id),
            plan: write::update_plan(self.schema, &m.name, &record, &values, read, &self.ctx, d),
            allowed,
            then,
        }
    }

    fn delete(&mut self, m: &Model, id: i64) -> Try {
        let (read, current) = self.read_before(m, &self.world.records[&m.name][&id]);
        let (d, record) = (self.db.dialect(), Value::Int(id));
        Try {
            what: format!("delete {}#{id}, at {read:?}", m.name),
            id: Some(id),
            plan: write::delete_plan(self.schema, &m.name, &record, read, &self.ctx, d),
            allowed: self.may(self.world, m, Action::Delete, id) && current,
            then: None,
        }
    }

    /// Add someone to one of the record's sets, or take them out.
    fn member(&mut self, m: &Model, id: i64) -> Option<Try> {
        let sets = m.fields.values().filter_map(|f| match &f.ty {
            FieldType::Many { target, .. } => Some((f, target)),
            _ => None,
        });
        let (f, target) = *self.rng.pick(&sets.collect::<Vec<_>>())?;
        let of: Vec<i64> = self.world.records.get(target)?.keys().copied().collect();
        let who = Ent {
            model: target.clone(),
            id: *self.rng.pick(&of)?,
        };
        let add = self.rng.chance(50);
        let rec = &self.world.records[&m.name][&id];
        let holds = matches!(rec.get(&f.name), Some(Val::List(all)) if all.contains(&who));
        let allowed =
            self.may_set(self.world, m, &f.name, id) && !self.managed(m, rec) && holds != add;
        let (record, whom) = (Value::Int(id), Value::Int(who.id));
        let (s, ctx, d) = (self.schema, &self.ctx, self.db.dialect());
        let then = allowed.then(|| {
            let mut after = self.world.clone();
            let mut rec = rec.clone();
            let mut all = match rec.remove(&f.name) {
                Some(Val::List(all)) => all,
                _ => Vec::new(),
            };
            all.retain(|e| *e != who);
            if add {
                all.push(who.clone());
            }
            rec.insert(f.name.clone(), Val::List(all));
            after.insert(&m.name, id, rec);
            let check = write::member_result_plan(s, &m.name, &record, &f.name, ctx, d);
            (check, self.may_set(&after, m, &f.name, id))
        });
        Some(Try {
            what: format!(
                "{} {}#{} in {}#{id}.{}",
                if add { "put" } else { "take" },
                who.model,
                who.id,
                m.name,
                f.name
            ),
            id: Some(id),
            plan: write::member_plan(s, &m.name, &record, &f.name, &whom, add, ctx, d),
            allowed,
            then,
        })
    }

    /// A new record like one of the world, of any tenant, or without saying
    /// which.
    fn create(&mut self, m: &Model) -> Try {
        let donors: Vec<&Record> = self.world.records[&m.name].values().collect();
        let tenant = self.schema.tenant_field(m);
        let left_out = self.rng.chance(50);
        let donor = self.rng.pick(&donors).copied().cloned().unwrap_or_default();
        let given: Vec<(String, Option<Val>)> = donor
            .into_iter()
            .filter(|(f, _)| !(left_out && Some(f.as_str()) == tenant))
            .filter(|(f, _)| m.fields.get(f).is_some_and(|f| self.given(m, f)))
            .map(|(f, v)| (f, Some(v)))
            .collect();
        // What the statement adds: the request's tenant, defaults and times.
        let mut rec: Record = (given.iter().cloned())
            .filter_map(|(f, v)| Some((f, v?)))
            .collect();
        let to_tenant = tenant.filter(|f| {
            matches!(&m.fields[*f].ty, FieldType::Ref { target }
                if Some(target) == self.schema.tenant.as_ref())
        });
        if let (Some(f), Some(t)) = (to_tenant, self.req.tenant) {
            rec.entry(f.to_string()).or_insert(Val::Int(t));
        }
        for f in m.fields.values() {
            let Some(default) = &f.default else { continue };
            rec.entry(f.name.clone()).or_insert(default.into());
        }
        stamp(m, &mut rec, Stamp::Created, self.req.now);
        stamp(m, &mut rec, Stamp::Updated, self.req.now);
        let possible = m.fields.values().all(|f| {
            let named = self.keyed(m, f, &rec).zip(rec.get(&f.name));
            named.is_none_or(|(may, id)| may.contains(id))
        });
        let mut after = self.world.clone();
        after.insert(&m.name, NEW, rec);
        let mut values = self.values(&given);
        if self.schema.runtime == proton_core::schema::Runtime::Proton {
            values.insert("id".into(), Some(Value::Int(NEW)));
        }
        let (ctx, d) = (&self.ctx, self.db.dialect());
        Try {
            what: format!("create {} {given:?}", m.name),
            id: None,
            plan: write::create_plan(self.schema, &m.name, &values, ctx, d)
                .and_then(|plan| possible.then_some(plan).ok_or("a key refuses it".into())),
            allowed: self.may(&after, m, Action::Create, NEW),
            then: None,
        }
    }

    /// Whether a client gives `f` for a new record.
    fn given(&self, m: &Model, f: &Field) -> bool {
        f.stamp.is_none()
            && !matches!(f.ty, FieldType::Many { .. } | FieldType::Roles)
            && !write::kept(self.schema, m, f)
    }

    fn values(&self, of: &[(String, Option<Val>)]) -> Values {
        let value = |v: &Val| match v {
            Val::Bool(b) => Some(Value::Bool(*b)),
            Val::Int(i) => Some(Value::Int(*i)),
            Val::Str(s) => Some(Value::Text(s.clone())),
            Val::Ent(e) => {
                let kind = self.schema.models[&e.model].principal.as_ref()?;
                Some(Value::Text(format!("{}:{}", kind.as_str(), e.id)))
            }
            _ => None,
        };
        (of.iter())
            .map(|(f, v)| (f.clone(), v.as_ref().and_then(value)))
            .collect()
    }

    fn run(&mut self, t: Try, out: &mut Written, seed: u64, caller: &str) -> Result<()> {
        let Ok(plan) = t.plan else {
            out.refused += 1;
            return Ok(());
        };
        out.run += 1;
        let kind = t.what.split(' ').next().unwrap_or_default().to_string();
        let kind = out.kinds.entry(kind).or_default();
        self.db.rows("BEGIN", &[])?;
        let mut written = self.wrote(&plan, t.id)?;
        let (mut rules, mut query) = (t.allowed, plan.sql);
        if let (true, Some((check, holds))) = (written, t.then) {
            let check = check.map_err(anyhow::Error::msg)?;
            written = self.wrote(&check, t.id)?;
            (rules, query) = (holds, check.sql);
            kind[2] += usize::from(!written);
        }
        kind[usize::from(!written)] += 1;
        self.db.rows("ROLLBACK", &[])?;
        out.made += usize::from(written);
        if written != rules {
            out.differ.push(WriteDiff {
                seed,
                caller: caller.into(),
                tenant: self.req.tenant,
                what: t.what,
                rules,
                written,
                query,
            });
        }
        Ok(())
    }

    /// Whether `plan` gave a row: of record `id`, where it is about one.
    fn wrote(&mut self, plan: &Plan, id: Option<i64>) -> Result<bool> {
        let rows = self.db.planned(plan)?;
        for row in &rows {
            let same = id.is_none_or(|id| row.first() == Some(&self.db.id(id)));
            ensure!(same, "wrote {row:?}, not {id:?}\n{}", plan.sql);
        }
        ensure!(rows.len() < 2, "wrote {} rows\n{}", rows.len(), plan.sql);
        Ok(!rows.is_empty())
    }
}

/// Set the times of `m` that a write sets.
fn stamp(m: &Model, rec: &mut Record, which: Stamp, now: i64) {
    for f in m.fields.values().filter(|f| f.stamp == Some(which)) {
        rec.insert(f.name.clone(), Val::Int(now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fuzz::{suite, tests::small};
    use crate::sandbox::{loose_ddl, Sandbox};
    use proton_core::sql::Dialect;

    /// Of every kind some are made and some are not, and some updates are
    /// undone for where they put the record.
    #[test]
    fn every_kind_of_write_is_tried_both_ways() {
        let schema = small("notes");
        let mut kinds: BTreeMap<String, [usize; 3]> = BTreeMap::new();
        for seed in 0..12 {
            let suite = suite(&schema, seed);
            let mut sb = Sandbox::with_tables(&loose_ddl(&schema, Dialect::Sqlite)).unwrap();
            sb.load(&schema, &suite).unwrap();
            let out = compare(&mut sb, &schema, &suite, seed).unwrap();
            assert!(out.differ.is_empty(), "{:#?}", out.differ.first());
            for (kind, n) in out.kinds {
                let all = kinds.entry(kind).or_default();
                (0..3).for_each(|i| all[i] += n[i]);
            }
        }
        for kind in ["create", "update", "delete", "put", "take"] {
            let [made, not, _] = kinds[kind];
            assert!(made > 0 && not > 0, "{kind}: {kinds:?}");
        }
        assert!(kinds["update"][2] > 0, "{kinds:?}");
    }
}

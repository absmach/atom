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
use proton_core::schema::{FieldType, Model};
use proton_core::write;
use proton_core::Schema;
use serde::Serialize;
use std::collections::BTreeSet;

/// What the writes of one world came to.
#[derive(Default)]
pub struct Written {
    /// Statements run.
    pub run: usize,
    /// Of those, the ones that wrote.
    pub made: usize,
    /// Refused before any statement: a text without its field's pattern, a
    /// number beyond its limit, a record of Atom's own.
    pub refused: usize,
    pub differ: Vec<WriteDiff>,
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
    /// For an update that is allowed: the check of what it leaves, and whether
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
                let mut tries = vec![on.delete(m, *id)];
                tries.extend(on.member(m, *id));
                for t in tries {
                    on.run(t, &mut out, seed, caller)?;
                }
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
            then: None,
        })
    }

    fn run(&mut self, t: Try, out: &mut Written, seed: u64, caller: &str) -> Result<()> {
        let Ok(plan) = t.plan else {
            out.refused += 1;
            return Ok(());
        };
        out.run += 1;
        self.db.rows("BEGIN", &[])?;
        let mut written = self.wrote(&plan, t.id)?;
        let (mut rules, mut query) = (t.allowed, plan.sql);
        if let (true, Some((check, holds))) = (written, t.then) {
            let check = check.map_err(anyhow::Error::msg)?;
            written = self.wrote(&check, t.id)?;
            (rules, query) = (holds, check.sql);
        }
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

//! Many records from a few lines: the `[[generate]]` blocks of a seed file.
//! What a block leaves out is filled in from the schema: references stay in
//! the record's tenant and callers are its members. The same file makes the
//! same records each time.

use proton_core::cases::{self, Suite};
use proton_core::eval::{Ent, Grant, Record, Val};
use proton_core::row_check::Side;
use proton_core::schema::{Field, FieldType, Model, Scalar, Schema, Scope, GRANT};
use proton_core::sql;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;
use toml::{Table, Value};

/// Ids of generated records start above this, clear of those people write.
pub const IDS: i64 = 1_000_000;
/// The most records the seeds of a project may generate.
const MOST: usize = 1_000_000;
/// How often a record is drawn again when it breaks a rule of the model.
const TRIES: usize = 60;

static FIRST: LazyLock<Vec<&str>> = LazyLock::new(|| {
    "ada ben chloe dario elif femi grace hugo ines jonas kira luka maya nils oona pavel quinn rosa soren tara umar vera wen xenia yusuf zoe milan jelena marko ana ivan sofia leo emma noah amara kofi priya arjun mei hiro yuki carlos lucia pedro fatima omar leila andrei katya".split(' ').collect()
});
static LAST: LazyLock<Vec<&str>> = LazyLock::new(|| {
    "adler bianchi costa dimitrov eriksen fischer garcia haas ito jovanovic kim larsen moreau novak okafor petrov quist rossi silva tanaka ueda varga weber xu yilmaz zeman popovic nikolic santos mendes laurent dubois schmidt keller brandt singh patel chen wang mensah diallo haddad rahman novikov sokolov walsh murphy reyes cruz".split(' ').collect()
});
static ADJECTIVE: LazyLock<Vec<&str>> = LazyLock::new(|| {
    "quarterly early shared careful weekly open final rough internal public steady simple costly regional technical annual urgent quiet narrow broad reliable fragile recent planned remote practical bright compact heavy light".split(' ').collect()
});
static NOUN: LazyLock<Vec<&str>> = LazyLock::new(|| {
    "budget roadmap launch lamp interview contract supplier release report design survey invoice schedule workshop handbook audit pipeline forecast campaign partner archive warehouse sensor meter table notebook newsletter dashboard bracket cable".split(' ').collect()
});
static VERB: LazyLock<Vec<&str>> = LazyLock::new(|| {
    "delays improves replaces supports explains blocks covers changes follows needs simplifies tests reviews tracks moves limits".split(' ').collect()
});
static TAIL: LazyLock<Vec<&str>> = LazyLock::new(|| {
    "before the end of the month|after the last review|without extra cost|in every region|as agreed last week|for the first time this year|while the old version still runs|with two people on it".split('|').collect()
});
/// What `{…}` may name in a text; with a capital, so does what it gives.
const WORDS: &str = "n i first last adjective noun sentence paragraph hex";

/// SplitMix64: small, and the same everywhere.
struct Dice(u64);

impl Dice {
    fn new(seed: &str) -> Self {
        // FNV-1a: a hash that stays the same between versions of Rust.
        Self(seed.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        }))
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// From `lo` to `hi`, both among them.
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        let span = (i128::from(hi) - i128::from(lo) + 1) as u128;
        (i128::from(lo) + (u128::from(self.next()) % span) as i128) as i64
    }

    fn pick<'a, T>(&mut self, of: &'a [T]) -> Option<&'a T> {
        let last = of.len().checked_sub(1)?;
        of.get(self.range(0, last as i64) as usize)
    }

    fn chance(&mut self, share: f64) -> bool {
        share >= 1.0 || (self.next() >> 11) as f64 / (1u64 << 53) as f64 <= share && share > 0.0
    }
}

/// How a block fills one field.
#[derive(Clone, Debug)]
enum Fill {
    /// Whatever fits the field; a caller holds the role, if one is named.
    Any {
        role: Option<String>,
    },
    Fixed(Val),
    Range(i64, i64),
    Text(String),
    /// A caller of this model.
    Caller(String),
    OneOf(Vec<Fill>),
    /// In this share of the records.
    Some(f64, Box<Fill>),
}

/// One record while it is drawn: the numbers and the person its texts name.
struct Draw {
    n: usize,
    i: usize,
    first: String,
    last: String,
}

/// A block, read and checked.
struct Plan<'a> {
    m: &'a Model,
    count: (i64, i64),
    each: Option<&'a Field>,
    fills: BTreeMap<&'a str, Fill>,
    /// The form of each field's text: the patterns, and whether it has them.
    forms: HashMap<&'a str, Vec<(regex::Regex, bool)>>,
}

/// The records so far, by what a new one may point at.
pub struct Generator<'a> {
    schema: &'a Schema,
    /// By model, and by the record they are in: its model and id, or none.
    pools: HashMap<(String, Option<Ent>), Vec<Ent>>,
    /// A tenant's callers, by model and role; the empty name is any.
    members: HashMap<(i64, String, String), Vec<Ent>>,
    /// The tenants a caller is in, and the tenant of a record.
    homes: HashMap<Ent, Vec<i64>>,
    tenants: HashMap<Ent, i64>,
    /// The values taken, for each rule that lets one record have them.
    taken: HashSet<String>,
    /// The times taken, where no two records may overlap.
    spans: HashMap<String, Vec<(i64, i64)>>,
    /// The records of the file being read.
    new: HashSet<Ent>,
    /// How many records of each model were generated.
    made: HashMap<String, usize>,
    last: i64,
}

impl<'a> Generator<'a> {
    pub fn new(schema: &'a Schema) -> Self {
        Self {
            schema,
            pools: HashMap::new(),
            members: HashMap::new(),
            homes: HashMap::new(),
            tenants: HashMap::new(),
            taken: HashSet::new(),
            spans: HashMap::new(),
            new: HashSet::new(),
            made: HashMap::new(),
            last: IDS,
        }
    }

    /// Take the fixtures and grants of a seed file, then add what its
    /// `[[generate]]` blocks make, or say what is wrong with them.
    pub fn file(&mut self, name: &str, text: &str, suite: &mut Suite) -> Result<(), Vec<String>> {
        self.new.clear();
        for m in sql::table_order(self.schema) {
            for (id, rec) in suite.world.records.get(&m.name).into_iter().flatten() {
                self.learn(m, *id, rec);
            }
        }
        for g in &suite.world.grants {
            self.taken.insert(grant_key(g));
        }
        let table: Table = text.parse().unwrap_or_default();
        let blocks = match table.get("generate") {
            None => return Ok(()),
            Some(Value::Array(a)) => a.as_slice(),
            Some(_) => return Err(vec!["write [[generate]], in two brackets".into()]),
        };
        let mut errors = Vec::new();
        for (i, b) in blocks.iter().enumerate() {
            let Some(b) = b.as_table() else { continue };
            // A block's own dice: a change to one leaves the others' records.
            let mut dice = Dice::new(&format!("{name} {i}"));
            let made = match b.contains_key("grant") {
                true => self.grants(b, &mut dice, suite),
                false => self.records(b, &mut dice, suite),
            };
            if let Err(e) = made {
                let of = b.get("model").or(b.get("grant"));
                let of = of.map(|m| format!(" ({m})")).unwrap_or_default();
                errors.push(format!("[[generate]] {}{of}: {e}", i + 1));
            }
        }
        match errors.is_empty() {
            true => Ok(()),
            false => Err(errors),
        }
    }

    fn learn(&mut self, m: &Model, id: i64, rec: &Record) {
        let me = ent(&m.name, id);
        self.last = self.last.max(id);
        self.new.insert(me.clone());
        let mut inside = vec![None];
        if let Some(t) = self.tenant(m, rec) {
            self.tenants.insert(me.clone(), t);
            inside.extend(self.schema.tenant.as_ref().map(|n| Some(ent(n, t))));
            if m.principal.is_some() {
                self.homes.entry(me.clone()).or_default().push(t);
                self.member(t, &me, &[]);
            }
            if m.membership && active(rec) {
                let roles = rec.values().find_map(|v| match v {
                    Val::Roles(r) => Some(self.schema.role_closure(r)),
                    _ => None,
                });
                let roles: Vec<String> = roles.into_iter().flatten().collect();
                for who in rec.values().filter_map(|v| match v {
                    Val::Ent(e) => Some(e.clone()),
                    _ => None,
                }) {
                    self.homes.entry(who.clone()).or_default().push(t);
                    self.member(t, &who, &roles);
                }
            }
        }
        for p in &m.parents {
            if let (Some(FieldType::Ref { target }), Some(Val::Int(to))) =
                (m.fields.get(p).map(|f| &f.ty), rec.get(p))
            {
                inside.push(Some(ent(target, *to)));
            }
        }
        for place in inside {
            let pool = self.pools.entry((m.name.clone(), place)).or_default();
            pool.push(me.clone());
        }
        let keys = self.keys(m, rec);
        self.taken.extend(keys);
        if let Some((key, start, end)) = self.span(m, rec) {
            self.spans.entry(key).or_default().push((start, end));
        }
    }

    fn member(&mut self, tenant: i64, who: &Ent, roles: &[String]) {
        for model in ["", who.model.as_str()] {
            for role in std::iter::once("").chain(roles.iter().map(String::as_str)) {
                let key = (tenant, model.to_string(), role.to_string());
                let all = self.members.entry(key).or_default();
                if all.last() != Some(who) {
                    all.push(who.clone());
                }
            }
        }
    }

    /// The tenant a record is in, by the field that says so.
    fn tenant(&self, m: &Model, rec: &Record) -> Option<i64> {
        let f = self.schema.tenant_field(m)?;
        let (FieldType::Ref { target }, Some(Val::Int(to))) = (&m.fields[f].ty, rec.get(f)) else {
            return None;
        };
        match Some(target) == self.schema.tenant.as_ref() {
            true => Some(*to),
            false => self.tenants.get(&ent(target, *to)).copied(),
        }
    }

    /// What `rec` takes for itself, for each unique rule of its model: within
    /// its tenant, as the tables have it.
    fn keys(&self, m: &Model, rec: &Record) -> Vec<String> {
        let single = m.fields.values().filter(|f| f.unique);
        let single = single.map(|f| vec![f.name.clone()]);
        let tenant = self.tenant(m, rec);
        single
            .chain(m.uniques.iter().cloned())
            .filter_map(|names| {
                let vals: Option<Vec<&Val>> = names.iter().map(|n| rec.get(n)).collect();
                Some(format!("{} {tenant:?} {names:?} {:?}", m.name, vals?))
            })
            .collect()
    }

    /// The time `rec` holds, where its model lets no two overlap, and what it
    /// holds it of.
    fn span(&self, m: &Model, rec: &Record) -> Option<(String, i64, i64)> {
        let of = m.no_overlap.as_ref()?;
        if of.unless.as_ref().is_some_and(|f| rec.contains_key(f)) {
            return None;
        }
        let same: Option<Vec<&Val>> = of.same.iter().map(|f| rec.get(f)).collect();
        let (Some(Val::Int(start)), Some(Val::Int(end))) = (rec.get(&of.start), rec.get(&of.end))
        else {
            return None;
        };
        let key = format!("{} {:?} {:?}", m.name, self.tenant(m, rec), same?);
        Some((key, *start, *end))
    }

    fn records(&mut self, b: &Table, dice: &mut Dice, suite: &mut Suite) -> Result<(), String> {
        only(b, &["model", "count", "each", "only_new", "fields"])?;
        let name = word(b, "model")?.ok_or("say which `model`")?;
        let schema = self.schema;
        let m = model(schema, name)?;
        if m.external || m.name == GRANT {
            return Err(match m.name == GRANT {
                true => "for grants, write `grant = \"…\"` in place of `model`".into(),
                false => format!("{name} is kept by the runtime, not by the app's tables"),
            });
        }
        let each = match word(b, "each")? {
            None => None,
            Some(f) => Some(
                m.fields
                    .get(f)
                    .filter(|f| matches!(f.ty, FieldType::Ref { .. } | FieldType::PrincipalRef))
                    .ok_or(format!("`each` is `{f}`, which is no reference of {name}"))?,
            ),
        };
        let mut fills = BTreeMap::new();
        for (k, v) in b
            .get("fields")
            .and_then(Value::as_table)
            .into_iter()
            .flatten()
        {
            let f = m
                .fields
                .get(k)
                .ok_or(format!("{name} has no field `{k}`"))?;
            let fill = fill(schema, f, v).map_err(|e| format!("`{k}`: {e}"))?;
            fills.insert(f.name.as_str(), fill);
        }
        let plan = Plan {
            m,
            count: count(b)?,
            each,
            fills,
            forms: m.fields.values().map(forms).collect(),
        };
        // One round for each record the field may point at, or one in all.
        let rounds: Vec<Option<Ent>> = match each {
            None => vec![None],
            Some(f) => {
                let of = match (plan.fills.get(f.name.as_str()), &f.ty) {
                    (_, FieldType::Ref { target }) => self.pool(target, None),
                    (Some(Fill::Caller(model)), _) => self.pool(model, None),
                    _ => schema
                        .models
                        .values()
                        .filter(|m| m.principal.is_some())
                        .flat_map(|m| self.pool(&m.name, None))
                        .collect(),
                };
                if of.is_empty() {
                    return Err(format!("no seed so far holds a record for `{}`", f.name));
                }
                let new = b.get("only_new").and_then(Value::as_bool) == Some(true);
                let of = of.into_iter().filter(|e| !new || self.new.contains(e));
                of.map(Some).collect()
            }
        };
        let mut any = false;
        let mut why = None;
        for round in rounds {
            let count = dice.range(plan.count.0, plan.count.1) as usize;
            for i in 1..=count {
                match self.record(&plan, round.as_ref(), i, dice) {
                    Ok(rec) => {
                        any = true;
                        self.last += 1;
                        self.learn(m, self.last, &rec);
                        *self.made.entry(m.name.clone()).or_default() += 1;
                        suite.world.insert(&m.name, self.last, rec);
                    }
                    Err(e) if each.is_none() => return Err(format!("stopped at {i}: {e}")),
                    // There is no room for another on this one.
                    Err(e) => {
                        why = Some(e);
                        break;
                    }
                }
            }
            self.enough()?;
        }
        match (any, why) {
            (false, Some(e)) => Err(e),
            _ => Ok(()),
        }
    }

    fn enough(&self) -> Result<(), String> {
        match self.made.values().sum::<usize>() > MOST {
            true => Err(format!("that is more than {MOST} records in all")),
            false => Ok(()),
        }
    }

    fn pool(&self, model: &str, inside: Option<Ent>) -> Vec<Ent> {
        let key = (model.to_string(), inside);
        self.pools.get(&key).cloned().unwrap_or_default()
    }

    /// Draw a record until one keeps the rules of its model.
    fn record(
        &self,
        plan: &Plan,
        each: Option<&Ent>,
        i: usize,
        dice: &mut Dice,
    ) -> Result<Record, String> {
        let mut why = String::new();
        let n = self.made.get(&plan.m.name).copied().unwrap_or(0) + 1;
        for t in 0..TRIES {
            match self.attempt(plan, each, (n, i), t >= TRIES / 2, dice) {
                Ok(rec) => return Ok(rec),
                Err(e) => why = e,
            }
        }
        Err(why)
    }

    fn attempt(
        &self,
        plan: &Plan,
        each: Option<&Ent>,
        (n, i): (usize, usize),
        numbered: bool,
        dice: &mut Dice,
    ) -> Result<Record, String> {
        let m = plan.m;
        let mut rec = Record::new();
        if let (Some(f), Some(e)) = (plan.each, each) {
            rec.insert(f.name.clone(), reference(f, e));
        }
        let scope = self.schema.tenant_field(m);
        // The tenant first, then what the record is in: the rest follows.
        if let Some(f) = scope.filter(|f| !rec.contains_key(*f)) {
            if let Some(v) = self.home(plan, &m.fields[f], each, dice)? {
                rec.insert(f.to_string(), v);
            }
        }
        let tenant = self.tenant(m, &rec);
        if let (Some(e), Some(t)) = (each, tenant) {
            if self.tenants.get(e).is_some_and(|x| *x != t) {
                return Err(format!("{}#{} is in another tenant", e.model, e.id));
            }
        }
        let mut draw = Draw {
            n,
            i,
            first: some_word(&FIRST, dice),
            last: some_word(&LAST, dice),
        };
        let mut fields: Vec<&Field> = m.fields.values().collect();
        // When it ends, unless the block says, follows from when it starts.
        let until = m.no_overlap.as_ref().filter(|of| {
            let time = |f: &Field| matches!(&f.ty, FieldType::Scalar { scalar } if *scalar == Scalar::Timestamp);
            !plan.fills.contains_key(of.end.as_str()) && time(&m.fields[&of.end])
        });
        let ends = |f: &Field| until.is_some_and(|of| of.end == f.name);
        fields.sort_by_key(|f| (ends(f), !m.parents.contains(&f.name)));
        for f in fields {
            if rec.contains_key(&f.name) || scope == Some(f.name.as_str()) {
                continue;
            }
            let needed = !f.optional
                && f.default.is_none()
                && f.stamp.is_none()
                && !matches!(f.ty, FieldType::Many { .. });
            if let Some(of) = until.filter(|_| ends(f)) {
                if let Some(Val::Int(start)) = rec.get(&of.start) {
                    let end = Val::Int(start + dice.range(2, 8) * 15 * 60);
                    rec.insert(f.name.clone(), end);
                    continue;
                }
            }
            let any = Fill::Any { role: None };
            let fill = match plan.fills.get(f.name.as_str()) {
                Some(fill) => fill,
                None if needed => &any,
                None => continue,
            };
            let v = self.value(plan, f, fill, tenant, &rec, numbered, &mut draw, dice)?;
            if let Some(v) = v {
                rec.insert(f.name.clone(), v);
            }
        }
        // Mending one may undo another: as many rounds as there are.
        for c in (0..m.checks.len()).flat_map(|_| &m.checks) {
            let Some(Val::Int(left)) = rec.get(&c.left).cloned() else {
                continue;
            };
            let right = match &c.right {
                Side::Number(n) => Some(*n),
                Side::Field(f) => match rec.get(f) {
                    Some(Val::Int(n)) => Some(*n),
                    _ => None,
                },
            };
            let Some(right) = right else { continue };
            let (l, r) = c.mend(left, right);
            rec.insert(c.left.clone(), Val::Int(l));
            if let Side::Field(f) = &c.right {
                rec.insert(f.clone(), Val::Int(r));
            }
        }
        if let Some((key, start, end)) = self.span(m, &rec) {
            let held = self.spans.get(&key).into_iter().flatten();
            if held.into_iter().any(|(s, e)| *s < end && start < *e) {
                return Err(format!(
                    "no time is left for a {}: give a wider range",
                    m.name
                ));
            }
        }
        match self.keys(m, &rec).iter().any(|k| self.taken.contains(k)) {
            true => Err(format!(
                "no {} is left that differs from the others where it must: {}",
                m.name,
                unique_fields(m)
            )),
            false => Ok(rec),
        }
    }

    /// Where the record is: the value of the field that says its tenant.
    fn home(
        &self,
        plan: &Plan,
        f: &Field,
        each: Option<&Ent>,
        dice: &mut Dice,
    ) -> Result<Option<Val>, String> {
        let FieldType::Ref { target } = &f.ty else {
            return Ok(None);
        };
        let root = Some(target) == self.schema.tenant.as_ref();
        if root && !plan.m.membership {
            if let Some(e) = each {
                if let Some(t) = self.tenants.get(e) {
                    return Ok(Some(Val::Int(*t)));
                }
                // A caller's records are where the caller is a member.
                if let Some(of) = self.homes.get(e) {
                    if !plan.fills.contains_key(f.name.as_str()) {
                        return Ok(dice.pick(of).map(|t| Val::Int(*t)));
                    }
                }
            }
        }
        let mut fill = plan.fills.get(f.name.as_str());
        while let Some(Fill::OneOf(of)) = fill {
            fill = dice.pick(of);
        }
        match fill {
            Some(Fill::Fixed(v)) => Ok(Some(v.clone())),
            None if f.optional => Ok(None),
            Some(Fill::Some(share, _)) if !dice.chance(*share) => Ok(None),
            _ => match self.one(target, None, dice) {
                Some(e) => Ok(Some(Val::Int(e.id))),
                None => Err(format!("no seed so far holds a {target}")),
            },
        }
    }

    /// One record of `model`, in `inside`.
    fn one(&self, model: &str, inside: Option<Ent>, dice: &mut Dice) -> Option<Ent> {
        let of = self.pools.get(&(model.to_string(), inside))?;
        dice.pick(of).cloned()
    }

    #[allow(clippy::too_many_arguments)]
    fn value(
        &self,
        plan: &Plan,
        f: &Field,
        fill: &Fill,
        tenant: Option<i64>,
        rec: &Record,
        numbered: bool,
        draw: &mut Draw,
        dice: &mut Dice,
    ) -> Result<Option<Val>, String> {
        let m = plan.m;
        let form = plan.forms.get(f.name.as_str()).map_or(&[][..], |v| v);
        // Whom a membership brings in is not one of the members yet.
        let members = tenant.filter(|_| !m.membership);
        let number = matches!(&f.ty, FieldType::Scalar { scalar } if scalar.is_numeric());
        let v = match fill {
            Fill::Fixed(v) => v.clone(),
            Fill::Some(share, _) if !dice.chance(*share) => return Ok(None),
            Fill::Some(_, of) => {
                return self.value(plan, f, of, tenant, rec, numbered, draw, dice);
            }
            Fill::OneOf(of) => {
                let Some(one) = dice.pick(of) else {
                    return Ok(None);
                };
                return self.value(plan, f, one, tenant, rec, numbered, draw, dice);
            }
            Fill::Range(lo, hi) => match &f.ty {
                FieldType::Many { target, .. } => {
                    let mut set = BTreeSet::new();
                    for _ in 0..dice.range(*lo, *hi) {
                        set.extend(self.target(m, target, "", tenant, rec, dice));
                    }
                    Val::List(set.into_iter().collect())
                }
                _ => Val::Int(dice.range(*lo, *hi)),
            },
            Fill::Text(t) if number => {
                let text = write(t, draw, dice);
                Val::Int(
                    text.parse()
                        .map_err(|_| format!("`{}` is a number, which {text:?} is not", f.name))?,
                )
            }
            Fill::Text(t) => fits(f, form, write(t, draw, dice))?,
            Fill::Caller(model) => match self.caller(members, model, "", dice) {
                Some(e) => Val::Ent(e),
                None => return Err(nobody(f, model, "", tenant)),
            },
            Fill::Any { role } => {
                let role = role.as_deref().unwrap_or("");
                match &f.ty {
                    FieldType::Ref { target } => {
                        match self.target(m, target, role, tenant, rec, dice) {
                            Some(e) => Val::Int(e.id),
                            None if f.optional => return Ok(None),
                            None => return Err(nobody(f, target, role, tenant)),
                        }
                    }
                    FieldType::PrincipalRef => match self.caller(members, "", role, dice) {
                        Some(e) => Val::Ent(e),
                        None => return Err(nobody(f, "caller", role, tenant)),
                    },
                    FieldType::Enum { values, .. } => {
                        Val::Str(dice.pick(values).cloned().unwrap_or_default())
                    }
                    FieldType::Many { .. } => {
                        return Err(format!(
                            "say how many: `{} = {{ from = 0, to = 3 }}`",
                            f.name
                        ))
                    }
                    FieldType::Roles => {
                        return Err(format!("say which: `{} = [\"…\"]` gives each one", f.name))
                    }
                    FieldType::Scalar { scalar } => match scalar {
                        Scalar::Bool => Val::Bool(dice.chance(0.5)),
                        Scalar::Int | Scalar::BigInt => Val::Int(dice.range(1, 100)),
                        Scalar::Money => Val::Int(dice.range(1, 1000) * 100),
                        Scalar::Uuid => Val::Str(uuid(dice)),
                        Scalar::Text => fits(f, form, self.text(m, f, numbered, draw, dice))?,
                        Scalar::Json => Val::Str("{}".into()),
                        Scalar::Timestamp => {
                            return Err(format!(
                                "say when: `{} = {{ from = 2026-01-01, to = 2026-12-31 }}`",
                                f.name
                            ))
                        }
                        Scalar::Date | Scalar::Duration => {
                            return Err(format!(
                                "say how much: `{} = {{ from = 1, to = 90 }}`",
                                f.name
                            ))
                        }
                    },
                }
            }
        };
        Ok(Some(v))
    }

    /// A record of `target` for a reference of a record of `m`: in the same
    /// tenant, and in the same parent where both have one (a reply is on the
    /// document of the comment it answers).
    fn target(
        &self,
        m: &Model,
        target: &str,
        role: &str,
        tenant: Option<i64>,
        rec: &Record,
        dice: &mut Dice,
    ) -> Option<Ent> {
        let tm = self.schema.models.get(target)?;
        if tm.principal.is_some() && self.schema.models.values().any(|m| m.membership) {
            return self.caller(tenant, target, role, dice);
        }
        for p in m.parents.iter().filter(|p| tm.parents.contains(p)) {
            let (Some(a), Some(b)) = (m.fields.get(p), tm.fields.get(p)) else {
                continue;
            };
            if let (FieldType::Ref { target: at }, true, Some(Val::Int(id))) =
                (&a.ty, a.ty == b.ty, rec.get(p))
            {
                return self.one(target, Some(ent(at, *id)), dice);
            }
        }
        let inside = match (&tm.scope, &self.schema.tenant, tenant) {
            (Scope::TenantRoot, Some(root), Some(t)) => return Some(ent(root, t)),
            (Scope::Tenant { .. }, Some(root), Some(t)) => Some(ent(root, t)),
            _ => None,
        };
        self.one(target, inside, dice)
    }

    /// A caller of `model` (any, if empty): a member of `tenant`, if there is
    /// one.
    fn caller(&self, tenant: Option<i64>, model: &str, role: &str, dice: &mut Dice) -> Option<Ent> {
        if let Some(t) = tenant {
            let of = self.members.get(&(t, model.into(), role.into()))?;
            return dice.pick(of).cloned();
        }
        let kinds = self
            .schema
            .models
            .values()
            .filter(|m| m.principal.is_some());
        let kinds: Vec<_> = kinds
            .filter(|m| model.is_empty() || m.name == model)
            .filter_map(|m| self.pools.get(&(m.name.clone(), None)))
            .collect();
        dice.pick(&kinds).and_then(|of| dice.pick(of)).cloned()
    }

    /// Text for a field no fill is given for.
    fn text(
        &self,
        m: &Model,
        f: &Field,
        numbered: bool,
        draw: &mut Draw,
        dice: &mut Dice,
    ) -> String {
        let (lo, hi) = f.length.unwrap_or((0, u32::MAX));
        let form = match f.name.as_str() {
            _ if lo > 30 => "{hex}",
            "email" => "{first}.{last}{n}@example.com",
            "name" if m.principal.is_some() => "{First} {Last}",
            _ => "{Adjective} {noun}",
        };
        let mut out = write(form, draw, dice);
        // Every plain name is taken: number them.
        if numbered && f.unique && !form.contains("{n}") && lo <= 30 {
            out.push_str(&format!(" {}", draw.n));
        }
        out.chars().take(hi as usize).collect()
    }

    fn grants(&mut self, b: &Table, dice: &mut Dice, suite: &mut Suite) -> Result<(), String> {
        only(b, &["grant", "resource", "principal", "count", "each"])?;
        let names: Vec<String> = match b.get("grant") {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            _ => Vec::new(),
        };
        let field = |f| self.schema.models.get(GRANT)?.fields.get(f);
        let known = match field("grant").map(|f| &f.ty) {
            Some(FieldType::Enum { values, .. }) => values.clone(),
            _ => return Err("this app has no grants".into()),
        };
        if names.is_empty() {
            return Err("`grant` names a template, or a list of them".into());
        }
        if let Some(g) = names.iter().find(|g| !known.contains(g)) {
            return Err(format!(
                "no template is called `{g}`: there are {}",
                known.join(", ")
            ));
        }
        let resource = model(
            self.schema,
            word(b, "resource")?.ok_or("say which model is the `resource`")?,
        )?;
        let who = model(
            self.schema,
            word(b, "principal")?.ok_or("say which model is the `principal`")?,
        )?;
        let groups = field("group_type").map(|f| &f.ty);
        let group =
            matches!(groups, Some(FieldType::Enum { values, .. }) if values.contains(&who.name));
        if who.principal.is_none() && !group {
            return Err(format!("{} is no caller, nor a group of them", who.name));
        }
        let by_resource = match word(b, "each")? {
            None => None,
            Some("resource") => Some(true),
            Some("principal") => Some(false),
            Some(_) => return Err("`each` is \"resource\" or \"principal\"".into()),
        };
        let (lo, hi) = count(b)?;
        let rounds: Vec<Option<Ent>> = match by_resource {
            None => vec![None],
            Some(r) => {
                let of = self.pool(if r { &resource.name } else { &who.name }, None);
                of.into_iter().map(Some).collect()
            }
        };
        for round in rounds {
            for i in 1..=dice.range(lo, hi) {
                let made = (0..TRIES).find_map(|_| {
                    let of = match (&round, by_resource) {
                        (Some(e), Some(true)) => e.clone(),
                        (Some(e), _) if !group => {
                            let t = self.homes.get(e).and_then(|of| dice.pick(of)).copied();
                            self.near(resource, t, dice)?
                        }
                        (Some(e), _) => {
                            let t = self.tenants.get(e).copied();
                            self.near(resource, t, dice)?
                        }
                        _ => self.one(&resource.name, None, dice)?,
                    };
                    let tenant = match resource.scope {
                        Scope::TenantRoot => Some(of.id),
                        _ => self.tenants.get(&of).copied(),
                    };
                    let principal = match (&round, by_resource) {
                        (Some(e), Some(false)) => e.clone(),
                        _ if group => self.near(who, tenant, dice)?,
                        _ => self.caller(tenant, &who.name, "", dice)?,
                    };
                    let g = Grant {
                        grant: dice.pick(&names).cloned(),
                        role: None,
                        principal,
                        resource: of,
                        expires: None,
                    };
                    (!self.taken.contains(&grant_key(&g))).then_some(g)
                });
                match made {
                    Some(g) => {
                        self.taken.insert(grant_key(&g));
                        *self.made.entry(GRANT.into()).or_default() += 1;
                        suite.world.grants.push(g);
                    }
                    None if round.is_none() => {
                        return Err(format!(
                            "stopped at {i}: no {} is left to give {} to",
                            resource.name, who.name
                        ))
                    }
                    None => break,
                }
            }
            self.enough()?;
        }
        Ok(())
    }

    /// A record of `m` in `tenant`.
    fn near(&self, m: &Model, tenant: Option<i64>, dice: &mut Dice) -> Option<Ent> {
        match (&m.scope, &self.schema.tenant, tenant) {
            (Scope::TenantRoot, Some(root), Some(t)) => Some(ent(root, t)),
            (_, Some(root), Some(t)) => self.one(&m.name, Some(ent(root, t)), dice),
            _ => self.one(&m.name, None, dice),
        }
    }
}

fn ent(model: &str, id: i64) -> Ent {
    Ent {
        model: model.into(),
        id,
    }
}

fn reference(f: &Field, e: &Ent) -> Val {
    match f.ty {
        FieldType::PrincipalRef => Val::Ent(e.clone()),
        _ => Val::Int(e.id),
    }
}

/// Whether a membership counts: one with a status of its own must be active.
fn active(rec: &Record) -> bool {
    !matches!(rec.get("status"), Some(Val::Str(s)) if s != "active")
}

fn grant_key(g: &Grant) -> String {
    format!("{:?} {:?} {:?}", g.grant, g.principal, g.resource)
}

fn unique_fields(m: &Model) -> String {
    let single = m.fields.values().filter(|f| f.unique);
    let mut all: Vec<String> = single.map(|f| format!("`{}`", f.name)).collect();
    all.extend(m.uniques.iter().map(|u| format!("`{}`", u.join(", "))));
    all.join("; ")
}

fn nobody(f: &Field, model: &str, role: &str, tenant: Option<i64>) -> String {
    let with = match role {
        "" => String::new(),
        r => format!(" with the role {r}"),
    };
    let place = tenant.map_or(String::new(), |t| format!(" in tenant {t}"));
    format!(
        "`{}` needs a {model}{with}{place}, and no seed so far holds one",
        f.name
    )
}

fn model<'a>(schema: &'a Schema, name: &str) -> Result<&'a Model, String> {
    schema
        .models
        .get(name)
        .ok_or(format!("the schema has no model `{name}`"))
}

fn only(b: &Table, known: &[&str]) -> Result<(), String> {
    match b.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(format!("`{k}` is not one of {}", known.join(", "))),
        None => Ok(()),
    }
}

fn word<'a>(b: &'a Table, key: &str) -> Result<Option<&'a str>, String> {
    match b.get(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("`{key}` is a name in quotes")),
    }
}

/// `count = 5`, or `{ from = 1, to = 8 }`.
fn count(b: &Table) -> Result<(i64, i64), String> {
    let range = match b.get("count") {
        None => return Err("say how many: `count = 100`".into()),
        Some(Value::Integer(n)) => (*n, *n),
        Some(Value::Table(t)) => {
            only(t, &["from", "to"])?;
            range(t)?.ok_or("`count` is a number, or `{ from = 1, to = 8 }`")?
        }
        Some(_) => return Err("`count` is a number, or `{ from = 1, to = 8 }`".into()),
    };
    match range.0 < 0 || range.1 > MOST as i64 {
        true => Err(format!("`count` is from 0 to {MOST}")),
        false => Ok(range),
    }
}

fn range(t: &Table) -> Result<Option<(i64, i64)>, String> {
    let end = |k: &str| match t.get(k) {
        None => Ok(None),
        Some(Value::Integer(n)) => Ok(Some(*n)),
        Some(Value::Datetime(d)) => match (d.date, d.time) {
            (Some(d), None) => Ok(Some(
                days(i64::from(d.year), i64::from(d.month), i64::from(d.day)) * 86_400,
            )),
            _ => Err(format!("`{k}` is a day, as 2026-01-31")),
        },
        Some(_) => Err(format!("`{k}` is a number or a day, as 2026-01-31")),
    };
    match (end("from")?, end("to")?) {
        (None, None) => Ok(None),
        (Some(a), Some(b)) if a <= b => Ok(Some((a, b))),
        (Some(_), Some(_)) => Err("`from` is after `to`".into()),
        _ => Err("`from` and `to` go together".into()),
    }
}

/// Days from 1970-01-01 to a date of the Gregorian calendar.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let year = y.rem_euclid(400);
    let day = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + year * 365 + year / 4 - year / 100 + day - 719_468
}

/// What a block says of a field: a value, a list to take one from, or
/// `{ from, to }`, `{ of }`, `{ role }` and `{ share }`.
fn fill(schema: &Schema, f: &Field, v: &Value) -> Result<Fill, String> {
    let fixed = |v: &Value| cases::value(schema, &f.ty, v).map(Fill::Fixed);
    match (v, &f.ty) {
        (Value::Table(t), _) => {
            only(t, &["from", "to", "of", "role", "share"])?;
            let inner = match (t.get("of"), range(t)?) {
                (Some(_), Some(_)) => return Err("`of` and `from` do not go together".into()),
                (Some(of), None) => fill(schema, f, of)?,
                (None, Some((lo, hi))) => match &f.ty {
                    FieldType::Many { .. } if lo >= 0 && hi <= 1000 => Fill::Range(lo, hi),
                    FieldType::Scalar { scalar } if scalar.is_numeric() => Fill::Range(lo, hi),
                    _ => return Err("only numbers, times and sets take `from` and `to`".into()),
                },
                (None, None) => Fill::Any {
                    role: word(t, "role")?.map(String::from),
                },
            };
            if let Some(r) = word(t, "role")? {
                if !matches!(f.ty, FieldType::Ref { .. } | FieldType::PrincipalRef) {
                    return Err("only a reference to a caller takes `role`".into());
                }
                if !schema.roles.iter().any(|x| x == r) {
                    return Err(format!("no role is called `{r}`"));
                }
            }
            match t.get("share") {
                None => Ok(inner),
                Some(_) if !f.optional && f.default.is_none() && f.stamp.is_none() => {
                    Err("every record needs one, so it takes no `share`".into())
                }
                Some(s) => {
                    let s = s.as_float().or(s.as_integer().map(|i| i as f64));
                    let s = s.filter(|s| (0.0..=1.0).contains(s));
                    let s = s.ok_or("`share` is from 0 to 1")?;
                    Ok(Fill::Some(s, Box::new(inner)))
                }
            }
        }
        (Value::Array(a), FieldType::Roles) => a
            .iter()
            .map(|v| {
                let set = match v {
                    Value::Array(_) => v.clone(),
                    one => Value::Array(vec![one.clone()]),
                };
                match fixed(&set) {
                    Some(Fill::Fixed(Val::Roles(r))) => {
                        match r.iter().find(|r| !schema.roles.contains(r)) {
                            Some(r) => Err(format!("no role is called `{r}`")),
                            None => Ok(Fill::Fixed(Val::Roles(r))),
                        }
                    }
                    _ => Err("a list of roles, each record gets one of them".into()),
                }
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Fill::OneOf),
        (Value::Array(_), FieldType::Many { .. }) => {
            fixed(v).ok_or("a set is a list of ids".into())
        }
        (Value::Array(a), _) if a.is_empty() => Err("the list is empty".into()),
        (Value::Array(a), _) => a
            .iter()
            .map(|v| fill(schema, f, v))
            .collect::<Result<Vec<_>, _>>()
            .map(Fill::OneOf),
        (Value::String(s), FieldType::Enum { values, .. }) => match values.contains(s) {
            true => Ok(Fill::Fixed(Val::Str(s.clone()))),
            false => Err(format!("{s:?} is not one of {}", values.join(", "))),
        },
        (Value::String(s), FieldType::PrincipalRef) => match schema.models.get(s) {
            Some(m) if m.principal.is_some() => Ok(Fill::Caller(s.clone())),
            _ => fixed(v).ok_or("a caller, as \"human:7\", or a model of them".into()),
        },
        (Value::String(s), FieldType::Scalar { scalar }) if *scalar != Scalar::Bool => {
            for w in placeholders(s) {
                if !WORDS.split(' ').any(|k| k == w.to_lowercase()) {
                    return Err(format!(
                        "{{{w}}} is not one of {}",
                        WORDS.replace(' ', ", ")
                    ));
                }
            }
            Ok(Fill::Text(s.clone()))
        }
        (Value::Integer(_), FieldType::Scalar { scalar }) if scalar.is_numeric() => {
            fixed(v).ok_or(String::new())
        }
        (Value::Boolean(_), FieldType::Scalar { scalar }) if *scalar == Scalar::Bool => {
            fixed(v).ok_or(String::new())
        }
        (Value::Integer(_), FieldType::Ref { .. }) => fixed(v).ok_or(String::new()),
        _ => Err(format!("{v} is no value for it")),
    }
}

/// The names in `{…}`: letters only, so that JSON is left as it is.
fn placeholders(s: &str) -> impl Iterator<Item = &str> {
    s.split('{').skip(1).filter_map(|p| {
        let (w, _) = p.split_once('}')?;
        (!w.is_empty() && w.chars().all(|c| c.is_ascii_alphabetic())).then_some(w)
    })
}

/// A field's patterns. One Rust cannot read is left to the database.
fn forms(f: &Field) -> (&str, Vec<(regex::Regex, bool)>) {
    let of = [(&f.pattern, true), (&f.reject, false)];
    let read =
        |(p, has): (&Option<String>, bool)| Some((regex::Regex::new(p.as_ref()?).ok()?, has));
    (&f.name, of.into_iter().filter_map(read).collect())
}

/// `text` where the field takes it.
fn fits(f: &Field, form: &[(regex::Regex, bool)], text: String) -> Result<Val, String> {
    let n = text.chars().count();
    if let Some((lo, hi)) = f.length {
        if n < lo as usize || n > hi as usize {
            return Err(format!(
                "`{}` takes {lo} to {hi} characters, and {text:?} has {n}",
                f.name
            ));
        }
    }
    for (re, has) in form {
        if re.is_match(&text) != *has {
            return Err(format!(
                "{text:?} does not have the form `{}` must have",
                f.name
            ));
        }
    }
    Ok(Val::Str(text))
}

fn some_word(of: &[&str], dice: &mut Dice) -> String {
    dice.pick(of).map(ToString::to_string).unwrap_or_default()
}

fn sentence(dice: &mut Dice) -> String {
    format!(
        "The {} {} {} the {} {} {}.",
        some_word(&ADJECTIVE, dice),
        some_word(&NOUN, dice),
        some_word(&VERB, dice),
        some_word(&ADJECTIVE, dice),
        some_word(&NOUN, dice),
        some_word(&TAIL, dice)
    )
}

fn uuid(dice: &mut Dice) -> String {
    let (a, b) = (dice.next(), dice.next());
    format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xfff,
        b >> 52,
        b & 0xffff_ffff_ffff
    )
}

/// `form` with each `{…}` written out.
fn write(form: &str, draw: &Draw, dice: &mut Dice) -> String {
    let mut out = String::new();
    let mut rest = form;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let name = placeholders(rest).next().filter(|w| {
            // The one that starts here.
            rest[1..].starts_with(w) && rest[1 + w.len()..].starts_with('}')
        });
        let Some(name) = name else {
            out.push('{');
            rest = &rest[1..];
            continue;
        };
        let word = match name.to_lowercase().as_str() {
            "n" => draw.n.to_string(),
            "i" => draw.i.to_string(),
            "first" => draw.first.clone(),
            "last" => draw.last.clone(),
            "adjective" => some_word(&ADJECTIVE, dice),
            "noun" => some_word(&NOUN, dice),
            "sentence" => sentence(dice),
            "paragraph" => {
                let n = dice.range(3, 6);
                (0..n).map(|_| sentence(dice)).collect::<Vec<_>>().join(" ")
            }
            _ => format!(
                "{:016x}{:016x}{:016x}{:016x}",
                dice.next(),
                dice.next(),
                dice.next(),
                dice.next()
            ),
        };
        match name.starts_with(char::is_uppercase) {
            true => {
                let mut c = word.chars();
                out.extend(c.next().into_iter().flat_map(char::to_uppercase));
                out.push_str(c.as_str());
            }
            false => out.push_str(&word),
        }
        rest = &rest[2 + name.len()..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proton_core::schema::{compile_for, Runtime};
    use proton_core::Source;

    const APP: &str = r#"
        @tenant entity Shop { @includes("clerk") admin: Role, clerk: Role };
        entity Status enum ["open", "paid"];
        entity Tag in [Shop] { shop: Shop, @unique name: String };
        entity Order in [Shop] {
          shop: Shop, customer: Human, @default("open") status: Status,
          total: Long, @type("timestamp") due?: Long, tags: Set<Tag>,
        };
        @unique("order, number")
        entity Note in [Shop, Order] {
          shop: Shop, order: Order, number: Long, answers?: Note,
          @length("5,40") text: String,
        };
        @check("opens < closes && seats >= 2") @no_overlap("seats, opens, closes")
        entity Slot in [Shop] { shop: Shop, opens: Long, closes: Long, seats: Long };
        @unique("human") entity Profile in [Shop] { shop: Shop, human: Human, email: String };"#;

    const PEOPLE: &str = r#"
        [fixtures]
        Shop = [{ id = 1, name = "Acme" }, { id = 2, name = "Bolt" }]
        Human = [{ id = 7, name = "ada" }]
        Membership = [{ id = 1, shop = 1, principal = "human:7", roles = ["admin"] }]
        [[generate]]
        model = "Human"
        count = 40
        [[generate]]
        model = "Membership"
        each = "principal"
        count = 1
        fields = { principal = "Human", roles = ["clerk", []] }
        "#;

    fn schema() -> Schema {
        let text = APP.to_string();
        let name = "schema/app.cedarschema".to_string();
        let c = compile_for(&[Source { name, text }], Runtime::Atom);
        c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics))
    }

    fn run(schema: &Schema, text: &str) -> Result<Suite, Vec<String>> {
        let mut suite = cases::parse(schema, "1.toml", text).unwrap();
        let mut g = Generator::new(schema);
        g.file("1.toml", text, &mut suite).map(|()| suite)
    }

    #[test]
    fn what_holds_a_time_ends_soon_after_it_starts() {
        let text = r#"@tenant entity Shop { name: String, admin: Role };
            @check("at < done") @no_overlap("shop, at, done")
            entity Visit in [Shop] { shop: Shop, @type("timestamp") at: Long, @type("timestamp") done: Long };"#;
        let name = "schema/app.cedarschema".to_string();
        let c = compile_for(
            &[Source {
                name,
                text: text.into(),
            }],
            Runtime::Atom,
        );
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let made = run(
            &schema,
            r#"
            [fixtures]
            Shop = [{ id = 1, name = "Acme" }]
            [[generate]]
            model = "Visit"
            count = 100
            fields = { at = { from = 2030-01-01, to = 2030-03-31 } }
            "#,
        );
        let visits = &made.unwrap().world.records["Visit"];
        assert_eq!(visits.len(), 100);
        for v in visits.values() {
            let (Some(Val::Int(at)), Some(Val::Int(done))) = (v.get("at"), v.get("done")) else {
                panic!("{v:?}");
            };
            assert!((1800..=7200).contains(&(done - at)), "{v:?}");
        }
    }

    fn int(rec: &Record, f: &str) -> i64 {
        match rec.get(f) {
            Some(Val::Int(i)) => *i,
            other => panic!("{f}: {other:?}"),
        }
    }

    #[test]
    fn records_keep_to_their_tenant_and_their_parent() {
        let s = schema();
        let text = PEOPLE.to_string()
            + r#"
            [[generate]]
            model = "Tag"
            each = "shop"
            count = 4
            [[generate]]
            model = "Order"
            count = 200
            [generate.fields]
            customer = { role = "clerk" }
            status = {}
            total = { from = 5, to = 9 }
            due = { from = 2026-01-01, to = 2026-01-02, share = 0.5 }
            tags = { from = 1, to = 2 }
            [[generate]]
            model = "Note"
            each = "order"
            count = { from = 0, to = 3 }
            fields = { number = "{i}", text = "{First} no. {n}", answers = { share = 0.9 } }
            [[generate]]
            model = "Profile"
            each = "human"
            count = 1
            [[generate]]
            model = "Slot"
            count = 20
            fields = { opens = { from = 1, to = 90 }, closes = { from = 1, to = 90 }, seats = { from = 2, to = 9 } }
            "#;
        let suite = run(&s, &text).unwrap();
        let w = &suite.world.records;
        // A `@check` holds on what is made up.
        assert_eq!(w["Slot"].len(), 20);
        let slots: Vec<&Record> = w["Slot"].values().collect();
        for (i, a) in slots.iter().enumerate() {
            for b in &slots[i + 1..] {
                let same = ["shop", "seats"].iter().all(|f| int(a, f) == int(b, f));
                let meet = int(a, "opens") < int(b, "closes") && int(b, "opens") < int(a, "closes");
                assert!(!(same && meet), "{a:?} {b:?}");
            }
        }
        for t in w["Slot"].values() {
            assert!(
                int(t, "opens") < int(t, "closes") && int(t, "seats") >= 2,
                "{t:?}"
            );
        }
        assert_eq!((w["Tag"].len(), w["Order"].len()), (8, 200));
        let clerk = |shop: i64, who: i64| {
            w["Membership"].values().any(|m| {
                int(m, "shop") == shop
                    && m["principal"] == Val::Ent(ent("Human", who))
                    && m["roles"] != Val::Roles(vec![])
            })
        };
        let (mut open, mut due) = (0, 0);
        for o in w["Order"].values() {
            let shop = int(o, "shop");
            assert!(clerk(shop, int(o, "customer")), "{o:?}");
            assert!((5..=9).contains(&int(o, "total")));
            open += i32::from(o["status"] == Val::Str("open".into()));
            if o.contains_key("due") {
                due += 1;
                assert!((1_767_225_600..=1_767_312_000).contains(&int(o, "due")));
            }
            let Val::List(tags) = &o["tags"] else {
                panic!()
            };
            assert!(!tags.is_empty());
            assert!(tags.iter().all(|t| int(&w["Tag"][&t.id], "shop") == shop));
        }
        assert!((60..140).contains(&open) && (60..140).contains(&due));
        let mut answers = 0;
        for n in w["Note"].values() {
            assert_eq!(int(n, "shop"), int(&w["Order"][&int(n, "order")], "shop"));
            if n.contains_key("answers") {
                answers += 1;
                let to = &w["Note"][&int(n, "answers")];
                assert_eq!(int(n, "order"), int(to, "order"));
            }
        }
        assert!(answers > 20, "{answers}");
        // One each, where that person is a member; ids no other caller has.
        assert_eq!(w["Profile"].len(), 41);
        assert!(w["Human"].keys().all(|id| *id == 7 || *id > IDS));
        // The same file, the same records.
        let again = run(&s, &text).unwrap();
        assert_eq!(format!("{:?}", again.world), format!("{:?}", suite.world));
    }

    #[test]
    fn what_a_block_cannot_make_is_said() {
        let s = schema();
        let wrong = |block: &str| {
            let text = format!("{PEOPLE}\n[[generate]]\n{block}");
            run(&s, &text).map(|_| ()).unwrap_err().join("\n")
        };
        for (block, says) in [
            ("count = 1", "say which `model`"),
            ("model = \"Nope\"\ncount = 1", "no model `Nope`"),
            ("model = \"Tag\"", "say how many"),
            ("model = \"Tag\"\ncuont = 1", "`cuont` is not one of"),
            (
                "model = \"Tag\"\ncount = 9\nfields = { nam = 1 }",
                "no field `nam`",
            ),
            (
                "model = \"Tag\"\ncount = 9\nfields = { name = \"same\" }",
                "stopped at 3: no Tag is left",
            ),
            (
                "model = \"Tag\"\ncount = 1\nfields = { name = \"{colour}\" }",
                "{colour} is not one of",
            ),
            ("model = \"Note\"\ncount = 1", "`order` needs a Order"),
            (
                "model = \"Order\"\ncount = 1\nfields = { status = \"gone\" }",
                "not one of open, paid",
            ),
            (
                "model = \"Order\"\ncount = 1\nfields = { customer = { role = \"boss\" } }",
                "no role is called `boss`",
            ),
            (
                "model = \"Order\"\ncount = 1\nfields = { total = { from = 2, to = 1 } }",
                "`from` is after `to`",
            ),
            ("model = \"Tag\"\ncount = 2000000", "`count` is from 0"),
            (
                "grant = \"reader\"\nresource = \"Order\"\nprincipal = \"Human\"\ncount = 1",
                "no grants",
            ),
        ] {
            let e = wrong(block);
            assert!(
                e.contains(says) && e.starts_with("[[generate]] 3"),
                "{block}: {e}"
            );
        }
    }

    #[test]
    fn text_is_written_from_its_form() {
        let mut dice = Dice::new("x");
        let draw = Draw {
            n: 12,
            i: 3,
            first: "ada".into(),
            last: "ito".into(),
        };
        let mut w = |form: &str| write(form, &draw, &mut dice);
        assert_eq!(
            w("{First} {last}{n}@{i} {\"a\":{}} {n"),
            "Ada ito12@3 {\"a\":{}} {n"
        );
        assert_eq!(w("{hex}").len(), 64);
        assert!(w("{Paragraph}").starts_with("The "));
        assert_eq!(
            (days(1970, 1, 1), days(2026, 1, 1), days(2024, 3, 1)),
            (0, 20454, 19783)
        );
    }
}

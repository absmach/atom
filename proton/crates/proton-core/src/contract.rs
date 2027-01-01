//! The contract between Proton and the runtime that serves an app (Atom).
//!
//! The runtime authenticates the caller and resolves their tenant membership
//! and roles into an [`AccessContext`]. Proton turns a request into a
//! [`Plan`]: SQL for one dialect, the values to bind in order, and the typed
//! columns it returns. The runtime binds and runs the plan and never edits it.
//!
//! A plan is made for one caller: roles and membership are folded into its
//! SQL and every value it needs is already bound, so it cannot be run for
//! anyone else, and running it needs no other check.

use crate::list::{self, ListQuery, Strategy, Summary, Value};
use crate::policy::{Action, FieldAction, Target};
use crate::schema::{FieldType, Model, Scalar, Schema};
use crate::sql::{self, Dialect};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// Who is asking, as the runtime established it. Never taken from the client.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AccessContext {
    pub caller: Caller,
    /// The tenant the request is made in, if any.
    #[serde(default)]
    pub tenant: Option<Value>,
    /// Whether the caller is an active member of `tenant`.
    #[serde(default)]
    pub member: bool,
    /// The roles the caller holds in `tenant`, as the tenant model declares
    /// them; Proton applies their inheritance.
    #[serde(default)]
    pub roles: BTreeSet<String>,
    /// The scopes of a scoped access token; `None` when no token limits the
    /// caller.
    #[serde(default)]
    pub scopes: Option<BTreeSet<Scope>>,
    /// Single records a scoped token reaches, where it holds no scope for
    /// their whole model.
    #[serde(default)]
    pub scoped_records: Vec<ScopedRecord>,
    /// Seconds since the Unix epoch.
    pub now: i64,
    /// The calendar at `now` in the tenant's time zone, as the runtime
    /// works it out ([`crate::clock::Clock::at`]). Required: a default
    /// would be a calendar `now` does not show.
    pub clock: crate::clock::Clock,
    /// Roles the caller holds on the platform, outside any tenant (Atom's
    /// `atom-admin`); rules name them as `context.platform_roles`.
    #[serde(default)]
    pub platform_roles: BTreeSet<String>,
    /// The request's attributes, as the app declares them on its actions:
    /// a broker topic's `subtopic` on `publish`.
    #[serde(default)]
    pub context: std::collections::BTreeMap<String, String>,
}

impl AccessContext {
    /// Whether the caller passes a tenant's guard: it is a member, or holds
    /// a platform role the rules name.
    pub fn admitted(&self, schema: &Schema) -> bool {
        // With no tenant there is none to be a member of: the guard lets the
        // request reach only records outside any tenant.
        self.tenant.is_none()
            || self.member
            || schema
                .platform_roles()
                .iter()
                .any(|r| self.platform_roles.contains(r))
    }

    /// The roles a plan is folded with: the caller's tenant roles with the
    /// ones they include, its platform roles as `platform:<role>`, and the
    /// request's attributes as `context:<name>=<value>`.
    pub fn plan_roles(&self, schema: &Schema) -> BTreeSet<String> {
        let mut roles = schema.role_closure(&self.roles.iter().cloned().collect::<Vec<_>>());
        roles.extend(
            self.platform_roles
                .iter()
                .map(|r| crate::policy::platform_key(r)),
        );
        roles.extend(
            self.context
                .iter()
                .map(|(k, v)| crate::policy::context_key(k, v)),
        );
        roles
    }

    /// What of `model` the caller's token lets it do `target` on: all of
    /// it, some records, or nothing.
    pub fn reach(&self, model: &str, target: &Target) -> Reach {
        let Some(scopes) = &self.scopes else {
            return Reach::All;
        };
        let action = match target {
            Target::Field(_, field) => Target::Action(field.as_action()),
            of => of.clone(),
        };
        let named = Scope {
            model: model.into(),
            action,
        };
        if scopes.contains(&named) {
            return Reach::All;
        }
        let ids: Vec<Value> = self
            .scoped_records
            .iter()
            .filter(|r| r.model == model && r.action == named.action)
            .map(|r| r.id.clone())
            .collect();
        if ids.is_empty() {
            Reach::Nothing
        } else {
            Reach::Records(ids)
        }
    }

    /// Whether the caller's token lets it do `target` on record `id` of
    /// `model`. What the rules say of it is another question.
    pub fn covers(&self, model: &str, target: &Target, id: &Value) -> bool {
        match self.reach(model, target) {
            Reach::All => true,
            Reach::Records(ids) => ids.contains(id),
            Reach::Nothing => false,
        }
    }

    /// The condition on record alias `t` that a scoped token adds: none,
    /// its records, or nothing.
    pub(crate) fn reach_sql(
        &self,
        model: &str,
        target: &Target,
        t: &str,
        d: Dialect,
    ) -> Option<String> {
        match self.reach(model, target) {
            Reach::All => None,
            Reach::Nothing => Some("1 = 0".into()),
            Reach::Records(ids) => {
                let ids: Vec<String> = ids
                    .iter()
                    .map(|v| match v {
                        Value::Int(i) => i.to_string(),
                        Value::Text(s) => id_literal(s, d),
                        Value::Bool(_) => "NULL".into(),
                    })
                    .collect();
                Some(format!("{t}.id IN ({})", ids.join(", ")))
            }
        }
    }
}

/// A record id written into SQL: PostgreSQL casts the text; SQLite keeps a
/// UUID as its 16 bytes, so one that is a UUID is written as a blob.
fn id_literal(s: &str, d: Dialect) -> String {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    let is_uuid = s.len() == 36 && hex.len() == 32 && hex.chars().all(|c| c.is_ascii_hexdigit());
    match d {
        Dialect::Sqlite if is_uuid => format!("x'{}'", hex.to_ascii_lowercase()),
        _ => sql::text(s),
    }
}

/// One record of `model` a scoped token reaches for `action`: a token limited
/// to single records. An id that is another model's reaches nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScopedRecord {
    pub model: String,
    #[serde(with = "named")]
    pub action: Target,
    pub id: Value,
}

/// What a scoped token reaches of a model, for one action.
#[derive(Clone, Debug, PartialEq)]
pub enum Reach {
    All,
    Records(Vec<Value>),
    Nothing,
}

/// A principal: its kind (`user`, `device`) and id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Caller {
    pub kind: String,
    pub id: Value,
}

impl Scope {
    /// What the action of a scope names: a record's, or one of the app's own.
    pub fn target(action: &str) -> Target {
        Action::parse(action).map_or_else(|| Target::Custom(action.into()), Target::Action)
    }
}

/// A scope's action, as its name.
mod named {
    use super::{Scope, Target};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(action: &Target, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(action)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Target, D::Error> {
        String::deserialize(d).map(|name| Scope::target(&name))
    }
}

/// What a scoped access token allows: one action on one model, a record's or
/// one of the app's own. Never a field's: that goes with its record's.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Scope {
    pub model: String,
    #[serde(with = "named")]
    pub action: Target,
}

/// SQL ready to run: bind `binds` in order to the placeholders `?1`, `?2`, …
/// (SQLite) or `$1`, `$2`, … (Postgres).
#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    pub dialect: Dialect,
    pub sql: String,
    pub binds: Vec<Bind>,
    pub columns: Vec<PlanColumn>,
}

impl Plan {
    /// Whether the best way to run it depends on its values: on a word that
    /// many records hold or few, or on how many there are to count.
    pub fn depends_on_values(&self) -> bool {
        let count = matches!(&self.columns[..], [c] if c.name == "count" && c.field == "count");
        count
            || (self.binds.iter())
                .any(|b| matches!(&b.source, Source::Query { name } if name == "s0"))
    }
}

/// One value to bind, where it came from, and what it is: an `Id` binds as
/// the runtime stores ids (a UUID on Atom), whatever form the value came in.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bind {
    pub source: Source,
    /// `None` binds NULL.
    pub value: Option<Value>,
    pub ty: ColumnType,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    Caller,
    CallerKind,
    Tenant,
    Now,
    /// `context.weekday`, `hour` or `minute`.
    Clock,
    /// A value of the request itself: a filter, or where the page starts.
    Query {
        name: String,
    },
}

/// A column the plan returns, in order.
#[derive(Clone, Debug, Serialize)]
pub struct PlanColumn {
    pub name: String,
    pub model: String,
    pub field: String,
    pub ty: ColumnType,
    /// NULL where the caller may not read the field.
    pub masked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ColumnType {
    /// A record's id, or a reference to one.
    Id,
    /// The kind (`user`, `device`) of a referenced principal.
    PrincipalKind,
    /// One of an enum's values, as text.
    Enum,
    /// A set of role names, as a JSON array.
    Roles,
    Scalar {
        scalar: Scalar,
    },
}

/// The records of `q.model` the caller may read, as a plan.
pub fn list_plan(
    schema: &Schema,
    q: &ListQuery,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    list_or_count(schema, q, ctx, d, Shape::Rows, Strategy::default())
}

/// [`list_plan`], finding the records by `strategy`.
pub fn list_plan_using(
    schema: &Schema,
    q: &ListQuery,
    ctx: &AccessContext,
    d: Dialect,
    strategy: Strategy,
) -> Result<Plan, String> {
    list_or_count(schema, q, ctx, d, Shape::Rows, strategy)
}

/// The related records of a list, as plans that run after it: one for each
/// time they are asked for, whatever the number of records.
#[derive(Clone, Debug, Serialize)]
pub struct RelatedPlan {
    /// What each record calls them.
    pub name: String,
    /// Where the ids of the records they belong to are, in the rows before.
    pub owners: String,
    pub model: String,
    /// Its rows say whose they are, in the column [`list::PARENT`].
    pub plan: Plan,
    /// They are the members of a set, by id alone (see [`set_plan`]).
    pub ids: bool,
    pub related: Vec<RelatedPlan>,
}

impl Plan {
    /// This plan of related records, for the records with these ids.
    pub fn of(mut self, ids: &[Json]) -> Self {
        let parents = Source::Query {
            name: "parents".into(),
        };
        for b in self.binds.iter_mut().filter(|b| b.source == parents) {
            b.value = Some(Value::Text(Json::from(ids).to_string()));
        }
        self
    }
}

/// The plans for `q.related` and `q.sets`, all levels of them: whatever a list
/// may not ask is refused before it reads anything.
pub fn related_plans(
    schema: &Schema,
    q: &ListQuery,
    ctx: &AccessContext,
    d: Dialect,
    strategy: Strategy,
) -> Result<Vec<RelatedPlan>, String> {
    let one = |r: &list::Related| {
        let (owner, model) = r.models(schema, &q.model)?;
        let field = r.field.rsplit('.').next().expect("split gives one");
        let q = r.of(&model.name);
        let shape = Shape::Related(owner, field);
        Ok(RelatedPlan {
            name: r.called().into(),
            owners: r.owners(),
            model: model.name.clone(),
            plan: list_or_count(schema, &q, ctx, d, shape, strategy)?,
            ids: false,
            related: related_plans(schema, &q, ctx, d, strategy)?,
        })
    };
    let set = |field: &String| {
        let plan = set_plan(schema, &q.model, field, ctx, d)?;
        Ok(RelatedPlan {
            name: field.clone(),
            owners: "id".into(),
            model: plan.columns[1].model.clone(),
            plan,
            ids: true,
            related: Vec::new(),
        })
    };
    (q.related.iter().map(one))
        .chain(q.sets.iter().map(set))
        .collect()
}

/// Who is in set `field` of each of the records of `model` that [`Plan::of`]
/// names, which the caller may read, as a plan: rows of a record's id and a
/// member's, [`list::SET_LIMIT`] members at most of each. A record without a
/// row is one whose set the caller may not read; an empty set is one row with
/// no member. By the rule of [`members_plan`], which gives one record's.
pub fn set_plan(
    schema: &Schema,
    model: &str,
    field: &str,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let read = Target::Field(field.into(), FieldAction::Read);
    known(schema, model, &read)?;
    let m = &schema.models[model];
    let set = Set::of(schema, m, field)?;
    let some = format!(
        "SELECT DISTINCT s.{its} FROM {table} s WHERE s.{own} = t.id ORDER BY s.{its} LIMIT {}",
        list::SET_LIMIT,
        its = set.member,
        table = set.table,
        own = set.own,
    );
    let members = match d {
        Dialect::Postgres => format!("LEFT JOIN LATERAL ({some}) j ON true"),
        Dialect::Sqlite => format!(
            "LEFT JOIN {} j ON j.{} = t.id AND j.{} IN ({some})",
            set.table, set.own, set.member
        ),
    };
    let text = format!(
        "SELECT DISTINCT own_p.id AS {}, j.{} AS id\nFROM {} own_p\nJOIN {} t ON t.id = own_p.id AND ({})\n{members}\nORDER BY 1, 2",
        sql::ident(list::PARENT),
        set.member,
        list::owners_sql(schema, d),
        sql::ident(&m.table),
        allowed(schema, m, &read, ctx, d),
    );
    let (sql, binds) = bind(&text, d, |name| owners_bind(ctx, name))?;
    let id = |name: &str, model: &str| PlanColumn {
        name: name.into(),
        model: model.into(),
        field: "id".into(),
        ty: ColumnType::Id,
        masked: false,
    };
    Ok(Plan {
        dialect: d,
        sql,
        binds,
        columns: vec![id(list::PARENT, model), id("id", set.target)],
    })
}

/// Which of `targets` the caller may do with each of the records of `model`
/// that [`Plan::of`] names, as a plan: a row for each, its id and then yes or
/// no for each target, in their order and named by their place. The filters
/// are those of [`check_target_plan`], so that the two never disagree.
pub fn allowed_each_plan(
    schema: &Schema,
    model: &str,
    targets: &[Target],
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = (schema.models.get(model)).ok_or_else(|| format!("unknown model `{model}`"))?;
    let column = |name: String, ty| PlanColumn {
        name,
        model: model.into(),
        field: "id".into(),
        ty,
        masked: false,
    };
    let mut select = vec!["t.id AS id".to_string()];
    let mut columns = vec![column("id".into(), ColumnType::Id)];
    let yes_or_no = ColumnType::Scalar {
        scalar: Scalar::Bool,
    };
    for (i, target) in targets.iter().enumerate() {
        known(schema, model, target)?;
        let rule = allowed(schema, m, target, ctx, d);
        select.push(format!("CASE WHEN {rule} THEN TRUE ELSE FALSE END AS a{i}"));
        columns.push(column(format!("a{i}"), yes_or_no));
    }
    let text = format!(
        "SELECT {}\nFROM {} own_p\nJOIN {} t ON t.id = own_p.id",
        select.join(",\n  "),
        list::owners_sql(schema, d),
        sql::ident(&m.table),
    );
    let (sql, binds) = bind(&text, d, |name| owners_bind(ctx, name))?;
    Ok(Plan {
        dialect: d,
        sql,
        binds,
        columns,
    })
}

/// What to bind to `:name` for a request in `ctx` about the records that
/// [`Plan::of`] names.
fn owners_bind(ctx: &AccessContext, name: &str) -> Result<Bind, String> {
    let mut b = request_bind(ctx, "parents", &Value::Text("[]".into()), name)?;
    if name == "parents" {
        b.ty = ColumnType::Scalar {
            scalar: Scalar::Text,
        };
    }
    Ok(b)
}

/// Where a set keeps its members, as SQL names it.
struct Set<'a> {
    target: &'a str,
    table: String,
    /// The column of the record that has it, and that of a member.
    own: String,
    member: String,
}

impl<'a> Set<'a> {
    fn of(schema: &Schema, m: &'a Model, field: &str) -> Result<Self, String> {
        match m.fields.get(field).map(|f| &f.ty) {
            Some(FieldType::Many {
                target,
                through,
                self_column,
                target_column,
            }) => Ok(Self {
                target,
                table: sql::ident(&schema.models[through].table),
                own: sql::ident(self_column),
                member: sql::ident(target_column),
            }),
            _ => Err(format!("{}.{field} is not a set", m.name)),
        }
    }
}

/// How many records of `q.model` the caller may read in all, filters
/// applied: a plan returning one row of one count.
pub fn count_plan(
    schema: &Schema,
    q: &ListQuery,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    list_or_count(schema, q, ctx, d, Shape::Count, Strategy::default())
}

/// [`count_plan`], finding the records by `strategy`.
pub fn count_plan_using(
    schema: &Schema,
    q: &ListQuery,
    ctx: &AccessContext,
    d: Dialect,
    strategy: Strategy,
) -> Result<Plan, String> {
    list_or_count(schema, q, ctx, d, Shape::Count, strategy)
}

/// The records the caller may read in groups, as `of` asks, finding them by
/// `strategy`. An average comes as `avg.f`, the sum, and `of.f`, how many.
pub fn summary_plan_using(
    schema: &Schema,
    of: &Summary,
    ctx: &AccessContext,
    d: Dialect,
    strategy: Strategy,
) -> Result<Plan, String> {
    list_or_count(schema, &of.records(), ctx, d, Shape::Groups(of), strategy)
}

/// The ids of every record of `models` the caller may do `target` on in the
/// tenants of `ctxs`, the contexts of one caller, as one column `id`: a
/// subquery (see [`shift`]) that puts what the caller may do into another
/// query. None when there is nothing.
///
/// Roles decide statically, so the tenants where the caller's roles and token
/// come to the same share one SELECT, over the tenant records (which must
/// exist): its size follows the role sets the caller holds, not its tenants.
pub fn ids_plan(
    schema: &Schema,
    models: &[&str],
    target: &Target,
    ctxs: &[AccessContext],
    d: Dialect,
) -> Result<Option<Plan>, String> {
    /// How many SELECTs go in one compound; SQLite takes no more than 500.
    const TERMS: usize = 200;
    /// The contexts, by place, in which one SELECT holds.
    struct Group {
        roles: BTreeSet<String>,
        reach: Reach,
        in_tenant: bool,
        filter: sql::RowFilter,
        of: Vec<usize>,
    }
    let tenants = schema.tenant.as_ref().and_then(|t| schema.models.get(t));
    let mut parts = Vec::new();
    for model in models {
        let m = schema
            .models
            .get(*model)
            .ok_or_else(|| format!("unknown model `{model}`"))?;
        known(schema, model, target)?;
        let mut groups: Vec<Group> = Vec::new();
        for (i, ctx) in ctxs.iter().enumerate() {
            let reach = ctx.reach(model, target);
            let outsider = !ctx.admitted(schema) && m.scope != crate::schema::Scope::Global;
            if outsider || reach == Reach::Nothing {
                continue;
            }
            let roles = ctx.plan_roles(schema);
            let in_tenant = ctx.tenant.is_some();
            match groups.iter_mut().find(|g| {
                g.in_tenant == in_tenant
                    && g.reach == reach
                    && g.roles == roles
                    && (ctxs[g.of[0]].clock == ctx.clock || !g.filter.sql.contains(":clock_"))
            }) {
                Some(g) => g.of.push(i),
                None => groups.push(Group {
                    filter: match target {
                        Target::Action(Action::Read) => {
                            list::readable(schema, m, Some(&roles), d, false)
                        }
                        of => sql::row_filter(schema, model, of, Some(&roles), d, "t", false),
                    },
                    roles,
                    reach,
                    in_tenant,
                    of: vec![i],
                }),
            }
        }
        for g in groups {
            let mut from = format!("{} t", sql::ident(&m.table));
            let filter = g.filter;
            let mut wh = vec![list::substitute(&filter.sql, |name| {
                crate::clock::Part::of_param(name).map(|_| format!(":{name}_{}", g.of[0]))
            })];
            wh.extend(ctxs[g.of[0]].reach_sql(model, target, "t", d));
            if let Some(w) = tenants.filter(|_| g.in_tenant) {
                let w = sql::ident(&w.table);
                if let [one] = g.of.as_slice() {
                    // A constant tenant lets both engines hoist grant lookups.
                    // Keep the existence check even for a global record.
                    let tenant = format!(":tenant_{one}");
                    wh[0] = list::substitute(&wh[0], |n| (n == "tenant").then(|| tenant.clone()));
                    wh.push(format!(
                        "EXISTS (SELECT 1 FROM {w} w WHERE w.id = {tenant})"
                    ));
                } else {
                    let of: Vec<String> = g.of.iter().map(|i| format!(":tenant_{i}")).collect();
                    let is = format!("w.id IN ({})", of.join(", "));
                    wh[0] = list::substitute(&wh[0], |n| (n == "tenant").then(|| "w.id".into()));
                    if d == Dialect::Postgres && filter.reads_grants {
                        // OFFSET 0 keeps the grant lookup inside the per-tenant subquery.
                        from = format!(
                            "{w} w CROSS JOIN LATERAL \
                             (SELECT t.id FROM {from} WHERE ({}) OFFSET 0) t",
                            wh.join(") AND (")
                        );
                        wh = vec![is];
                    } else {
                        from = format!("{w} w CROSS JOIN {from}");
                        wh.push(is);
                    }
                }
            }
            parts.push(format!(
                "SELECT t.id FROM {from} WHERE ({})",
                wh.join(") AND (")
            ));
        }
    }
    let Some(ctx) = ctxs.first().filter(|_| !parts.is_empty()) else {
        return Ok(None);
    };
    while parts.len() > TERMS {
        parts = parts
            .chunks(TERMS)
            .map(|c| format!("SELECT id FROM ({}) part", c.join("\nUNION ALL\n")))
            .collect();
    }
    let (sql, binds) = bind(&parts.join("\nUNION ALL\n"), d, |name| {
        let (source, value, ty) = match name {
            "caller" => (Source::Caller, Some(ctx.caller.id.clone()), ColumnType::Id),
            "caller_kind" => (
                Source::CallerKind,
                Some(Value::Text(ctx.caller.kind.clone())),
                ColumnType::PrincipalKind,
            ),
            n if n.starts_with("clock_") => {
                let (part, i) = n.rsplit_once('_').ok_or_else(|| missing(n))?;
                let local = i
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| ctxs.get(i))
                    .ok_or_else(|| missing(n))?;
                clock_bind(part, &local.clock)?
            }
            "now" => (
                Source::Now,
                Some(Value::Int(ctx.now)),
                ColumnType::Scalar {
                    scalar: Scalar::Timestamp,
                },
            ),
            // Left in place only outside any tenant.
            "tenant" => (Source::Tenant, None, ColumnType::Id),
            _ => {
                let of = name
                    .strip_prefix("tenant_")
                    .and_then(|i| ctxs.get(i.parse::<usize>().ok()?))
                    .ok_or_else(|| missing(name))?;
                (Source::Tenant, of.tenant.clone(), ColumnType::Id)
            }
        };
        Ok(Bind { source, value, ty })
    })?;
    Ok(Some(Plan {
        dialect: d,
        sql,
        binds,
        columns: vec![PlanColumn {
            name: "id".into(),
            model: String::new(),
            field: "id".into(),
            ty: ColumnType::Id,
            masked: false,
        }],
    }))
}

/// What a list plan returns: the page of rows, their count, or groups.
#[derive(Clone, Copy)]
enum Shape<'a> {
    Rows,
    Count,
    /// Or their groups: the query is of their records.
    Groups(&'a Summary),
    /// The rows of each record that they belong to, by its field.
    Related(&'a Model, &'a str),
}

/// `sql` with each placeholder (`$n` or `?n`, outside quoted strings) moved
/// up by `by`, so a plan's binds can follow `by` binds of a query it goes in.
pub fn shift(sql: &str, d: Dialect, by: usize) -> String {
    let mark = mark(d);
    placeholders(sql, d, |n| format!("{mark}{}", n + by))
}

/// `sql` with each placeholder (outside quoted strings) replaced by what
/// `with` says for its number, from 1.
pub fn placeholders(sql: &str, d: Dialect, with: impl Fn(usize) -> String) -> String {
    let mark = mark(d);
    let mut out = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if c == '\'' {
            quoted = !quoted;
        }
        if c != mark || quoted || !chars.peek().is_some_and(char::is_ascii_digit) {
            out.push(c);
            continue;
        }
        let mut n = 0usize;
        while let Some(digit) = chars.peek().and_then(|c| c.to_digit(10)) {
            n = n * 10 + digit as usize;
            chars.next();
        }
        out.push_str(&with(n));
    }
    out
}

fn mark(d: Dialect) -> char {
    match d {
        Dialect::Sqlite => '?',
        Dialect::Postgres => '$',
    }
}

fn list_or_count(
    schema: &Schema,
    q: &ListQuery,
    ctx: &AccessContext,
    d: Dialect,
    shape: Shape,
    strategy: Strategy,
) -> Result<Plan, String> {
    // A role holds the roles it includes (`@includes`).
    let roles = ctx.plan_roles(schema);
    // A token limited to single records lists those only.
    let read = Target::Action(Action::Read);
    let reach = ctx.reach(&q.model, &read);
    let narrowed;
    let q = match &reach {
        Reach::Records(ids) => {
            let mut n = q.clone();
            n.filters.push(list::Filter {
                field: "id".into(),
                op: list::Op::In,
                value: None,
                values: ids.clone(),
                filters: Vec::new(),
            });
            narrowed = n;
            &narrowed
        }
        _ => q,
    };
    let member = Some(ctx.admitted(schema));
    let l = match shape {
        Shape::Related(owner, field) => {
            // Asked for by name, as a joined record is: refused, not empty.
            if reach == Reach::Nothing {
                return Err(format!("the token does not allow reading `{}`", q.model));
            }
            let of = (owner, field);
            let mut l = list::related_using(schema, of, q, Some(&roles), member, d, strategy)?;
            l.params.push(("parents".into(), Value::Text("[]".into())));
            l
        }
        Shape::Groups(of) => {
            let of = Summary {
                filters: q.filters.clone(),
                ..of.clone()
            };
            list::summary_using(schema, &of, Some(&roles), member, d, strategy)?
        }
        _ => list::list_using(schema, q, Some(&roles), member, d, strategy)?,
    };
    // A scoped token reads only the models it names: none of the listed
    // model, or a refusal for a related one asked for alongside it, or
    // reached by a filter or search, which tells what it holds as well.
    if let Some(m) = l.reached.iter().find(|m| ctx.reach(m, &read) != Reach::All) {
        return Err(format!("the token does not allow reading `{m}`"));
    }
    let scoped_out = reach == Reach::Nothing;
    let text = match (shape, scoped_out) {
        (Shape::Count, false) => l.count_sql.clone(),
        (_, false) => l.sql.clone(),
        (Shape::Count, true) => format!(
            "SELECT count(*) AS count FROM ({}) scoped WHERE 1 = 0",
            l.count_sql
        ),
        (_, true) => format!("SELECT * FROM ({}) scoped WHERE 1 = 0", l.sql),
    };
    let text = &text;
    let (sql, binds) = bind(text, d, |name| {
        let (source, value, ty) = match name {
            "caller" => (Source::Caller, Some(ctx.caller.id.clone()), ColumnType::Id),
            "caller_kind" => (
                Source::CallerKind,
                Some(Value::Text(ctx.caller.kind.clone())),
                ColumnType::PrincipalKind,
            ),
            "tenant" => (Source::Tenant, ctx.tenant.clone(), ColumnType::Id),
            n if n.starts_with("clock_") => clock_bind(n, &ctx.clock)?,
            "now" => (
                Source::Now,
                Some(Value::Int(ctx.now)),
                ColumnType::Scalar {
                    scalar: Scalar::Timestamp,
                },
            ),
            _ => {
                let (_, v) = l
                    .params
                    .iter()
                    .find(|(n, _)| n == name)
                    .ok_or_else(|| missing(name))?;
                (
                    Source::Query { name: name.into() },
                    Some(v.clone()),
                    query_type(schema, q, &l, name)?,
                )
            }
        };
        Ok(Bind { source, value, ty })
    })?;
    if matches!(shape, Shape::Count) {
        let columns = vec![PlanColumn {
            name: "count".into(),
            model: q.model.clone(),
            field: "count".into(),
            ty: ColumnType::Scalar {
                scalar: Scalar::BigInt,
            },
            masked: false,
        }];
        return Ok(Plan {
            dialect: d,
            sql,
            binds,
            columns,
        });
    }
    let columns = l
        .columns
        .into_iter()
        .map(|c| {
            let ty = column_type(schema, &c)?;
            Ok(PlanColumn {
                name: c.name,
                model: c.model,
                field: c.field,
                ty,
                masked: c.masked,
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(Plan {
        dialect: d,
        sql,
        binds,
        columns,
    })
}

/// Whether the caller in `ctx` may do `action` on record `id` of `model`, as
/// a plan: it returns one row when they may, none when they may not. The
/// filter is the one lists use, so a check and a list never disagree.
pub fn check_plan(
    schema: &Schema,
    model: &str,
    id: &Value,
    action: Action,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    check_target_plan(schema, model, id, &Target::Action(action), ctx, d)
}

/// [`check_plan`] for any target: a record action, a field action, or one
/// of the app's own actions (`publish`).
pub fn check_target_plan(
    schema: &Schema,
    model: &str,
    id: &Value,
    target: &Target,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = schema
        .models
        .get(model)
        .ok_or_else(|| format!("unknown model `{model}`"))?;
    known(schema, model, target)?;
    let text = format!(
        "SELECT 1 FROM {} t WHERE t.id = :record AND ({})",
        sql::ident(&m.table),
        allowed(schema, m, target, ctx, d)
    );
    let (sql, binds) = bind(&text, d, |name| request_bind(ctx, "record", id, name))?;
    Ok(Plan {
        dialect: d,
        sql,
        binds,
        columns: Vec::new(),
    })
}

/// Whether `target` names something `model` has: a field action needs the
/// field. One it does not have would be decided by the record's rule alone,
/// so a misspelt field would look allowed.
pub fn known(schema: &Schema, model: &str, target: &Target) -> Result<(), String> {
    let m = schema
        .models
        .get(model)
        .ok_or_else(|| format!("unknown model `{model}`"))?;
    match target {
        Target::Field(f, _) if !m.fields.contains_key(f) => {
            Err(format!("`{model}` has no field `{f}`"))
        }
        _ => Ok(()),
    }
}

/// The records of `model` the caller in `ctx` may do `target` on, among those
/// it may read, as a plan: their ids, in order, `limit` at most, after id
/// `after`. A page shorter than `limit` is the last.
pub fn allowed_plan(
    schema: &Schema,
    model: &str,
    target: &Target,
    ctx: &AccessContext,
    after: Option<&Value>,
    limit: u32,
    d: Dialect,
) -> Result<Plan, String> {
    let m = schema
        .models
        .get(model)
        .ok_or_else(|| format!("unknown model `{model}`"))?;
    known(schema, model, target)?;
    let read = Target::Action(Action::Read);
    let mut wh = vec![allowed(schema, m, &read, ctx, d)];
    if *target != read {
        wh.push(allowed(schema, m, target, ctx, d));
    }
    if after.is_some() {
        wh.push("t.id > :after_id".into());
    }
    let text = format!(
        "SELECT t.id FROM {} t WHERE ({}) ORDER BY t.id LIMIT {limit}",
        sql::ident(&m.table),
        wh.join(") AND (")
    );
    // Without `after` nothing names it.
    let none = Value::Int(0);
    let after = after.unwrap_or(&none);
    let (sql, binds) = bind(&text, d, |name| request_bind(ctx, "after_id", after, name))?;
    Ok(Plan {
        dialect: d,
        sql,
        binds,
        columns: vec![PlanColumn {
            name: "id".into(),
            model: model.into(),
            field: "id".into(),
            ty: ColumnType::Id,
            masked: false,
        }],
    })
}

/// Who is in set `field` of record `id` of `model`, for a caller who may read
/// the record and the field, as a plan: their ids, in order, `limit` at most,
/// after id `after`. No row means that the caller may not; an empty set is one
/// row with no id.
#[allow(clippy::too_many_arguments)]
pub fn members_plan(
    schema: &Schema,
    model: &str,
    id: &Value,
    field: &str,
    ctx: &AccessContext,
    after: Option<&Value>,
    limit: u32,
    d: Dialect,
) -> Result<Plan, String> {
    let read = Target::Field(field.into(), FieldAction::Read);
    known(schema, model, &read)?;
    let m = &schema.models[model];
    let set = Set::of(schema, m, field)?;
    let next = after.map_or(String::new(), |_| {
        format!(" AND j.{} > :after_id", set.member)
    });
    let text = format!(
        "SELECT DISTINCT j.{member} AS id FROM {} t LEFT JOIN {} j ON j.{} = t.id{next} \
         WHERE t.id = :record AND ({}) AND ({}) ORDER BY j.{member} LIMIT {limit}",
        sql::ident(&m.table),
        set.table,
        set.own,
        allowed(schema, m, &Target::Action(Action::Read), ctx, d),
        allowed(schema, m, &read, ctx, d),
        member = set.member,
    );
    let (sql, binds) = bind(&text, d, |name| match (name, after) {
        ("after_id", Some(after)) => request_bind(ctx, name, after, name),
        _ => request_bind(ctx, "record", id, name),
    })?;
    Ok(Plan {
        dialect: d,
        sql,
        binds,
        columns: vec![PlanColumn {
            name: "id".into(),
            model: set.target.into(),
            field: "id".into(),
            ty: ColumnType::Id,
            masked: false,
        }],
    })
}

/// Every record of `model` the caller in `ctx` may read, as a plan that
/// stands for its table: the table's own column names, a field the caller may
/// not read as NULL, in no order.
pub fn table_plan(
    schema: &Schema,
    model: &str,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Plan, String> {
    let m = schema
        .models
        .get(model)
        .ok_or_else(|| format!("unknown model `{model}`"))?;
    let (select, columns) = list::table_columns(schema, m, &ctx.plan_roles(schema), d);
    let text = format!(
        "SELECT {select} FROM {} t WHERE {}",
        sql::ident(&m.table),
        allowed(schema, m, &Target::Action(Action::Read), ctx, d)
    );
    // It has no id of its own.
    let (sql, binds) = bind(&text, d, |name| request_bind(ctx, "", &Value::Int(0), name))?;
    let columns = columns.into_iter().map(|c| {
        let ty = column_type(schema, &c)?;
        Ok(PlanColumn {
            name: c.name,
            model: c.model,
            field: c.field,
            ty,
            masked: c.masked,
        })
    });
    Ok(Plan {
        dialect: d,
        sql,
        binds,
        columns: columns.collect::<Result<_, String>>()?,
    })
}

/// The records of `m` the caller in `ctx` may do `target` on, as a condition
/// on alias `t`: a non-member reaches nothing inside a tenant, a scoped token
/// nothing it does not name.
fn allowed(
    schema: &Schema,
    m: &crate::schema::Model,
    target: &Target,
    ctx: &AccessContext,
    d: Dialect,
) -> String {
    let filter = if !ctx.admitted(schema) && m.scope != crate::schema::Scope::Global {
        "1 = 0".to_string()
    } else {
        sql::filter(schema, &m.name, target, Some(&ctx.plan_roles(schema)), d)
    };
    match ctx.reach_sql(&m.name, target, "t", d) {
        Some(c) => format!("({c}) AND ({filter})"),
        None => filter,
    }
}

/// What to bind to `:name` for a request in `ctx` with one id of its own,
/// `:own`.
fn request_bind(ctx: &AccessContext, own: &str, id: &Value, name: &str) -> Result<Bind, String> {
    let (source, value, ty) = match name {
        "caller" => (Source::Caller, Some(ctx.caller.id.clone()), ColumnType::Id),
        "caller_kind" => (
            Source::CallerKind,
            Some(Value::Text(ctx.caller.kind.clone())),
            ColumnType::PrincipalKind,
        ),
        "tenant" => (Source::Tenant, ctx.tenant.clone(), ColumnType::Id),
        n if n.starts_with("clock_") => clock_bind(n, &ctx.clock)?,
        "now" => (
            Source::Now,
            Some(Value::Int(ctx.now)),
            ColumnType::Scalar {
                scalar: Scalar::Timestamp,
            },
        ),
        n if n == own => (
            Source::Query { name: n.into() },
            Some(id.clone()),
            ColumnType::Id,
        ),
        other => return Err(missing(other)),
    };
    Ok(Bind { source, value, ty })
}

/// A `:clock_<part>` parameter: that part of `clock`.
pub(crate) fn clock_bind(
    name: &str,
    clock: &crate::clock::Clock,
) -> Result<(Source, Option<Value>, ColumnType), String> {
    let part = crate::clock::Part::of_param(name).ok_or_else(|| missing(name))?;
    Ok((
        Source::Clock,
        Some(Value::Int(clock.get(part))),
        ColumnType::Scalar {
            scalar: Scalar::Int,
        },
    ))
}

/// Who may do `target` on record `id` of `model`: the tenant's active
/// members whose rules allow it, as rows of `kind` and `id`, by id, `limit`
/// at most, after id `after`. Roles decide statically, so the runtime names
/// the role sets its members hold (`role_sets`); each is planned once, the
/// caller standing for each member who holds exactly it. A model outside the
/// tenant has every caller for a candidate, and is refused.
#[allow(clippy::too_many_arguments)]
pub fn holders_plan(
    schema: &Schema,
    model: &str,
    id: &Value,
    target: &Target,
    tenant: &Value,
    role_sets: &[BTreeSet<String>],
    after: Option<&Value>,
    limit: u32,
    now: i64,
    clock: &crate::clock::Clock,
    d: Dialect,
) -> Result<Plan, String> {
    let m = schema
        .models
        .get(model)
        .ok_or_else(|| format!("unknown model `{model}`"))?;
    known(schema, model, target)?;
    if m.scope == crate::schema::Scope::Global {
        return Err(format!(
            "`{model}` is not inside the tenant: everyone is a candidate"
        ));
    }
    let ms = schema
        .models
        .values()
        .find(|x| x.membership)
        .ok_or("the app has no memberships")?;
    let col = |name: &str| {
        ms.fields
            .get(name)
            .map(|f| sql::ident(&f.column))
            .ok_or_else(|| format!("memberships have no `{name}`"))
    };
    let principal = &ms
        .fields
        .get("principal")
        .ok_or("memberships have no `principal`")?
        .column;
    let (pid, pkind) = (
        sql::ident(principal),
        sql::ident(&sql::kind_column(principal)),
    );
    let (roles_col, status) = (col("roles")?, col("status")?);
    let tenant_col = match &ms.scope {
        crate::schema::Scope::Tenant { field } => sql::ident(&ms.fields[field].column),
        _ => return Err("memberships are not inside the tenant".into()),
    };
    let mut parts = Vec::new();
    for set in role_sets {
        let roles = schema.role_closure(&set.iter().cloned().collect::<Vec<_>>());
        let filter = sql::filter(schema, model, target, Some(&roles), d)
            .replace(":caller_kind", &format!("w.{pkind}"))
            .replace(":caller", &format!("w.{pid}"));
        let names = set
            .iter()
            .map(|r| sql::text(r))
            .collect::<Vec<_>>()
            .join(", ");
        let exactly = match d {
            Dialect::Postgres => format!("w.{roles_col} @> ARRAY[{names}]::text[] AND w.{roles_col} <@ ARRAY[{names}]::text[]"),
            Dialect::Sqlite => format!(
                "NOT EXISTS (SELECT 1 FROM json_each(w.{roles_col}) r WHERE r.value NOT IN ({names})) AND (SELECT count(DISTINCT r.value) FROM json_each(w.{roles_col}) r) = {}",
                set.len()
            ),
        };
        let exactly = if set.is_empty() && d == Dialect::Sqlite {
            format!("NOT EXISTS (SELECT 1 FROM json_each(w.{roles_col}))")
        } else {
            exactly
        };
        parts.push(format!(
            "SELECT w.{pkind} AS kind, w.{pid} AS id FROM {} w WHERE w.{tenant_col} = :tenant AND w.{status} = 'active' AND {exactly} AND EXISTS (SELECT 1 FROM {} t WHERE t.id = :record AND ({filter}))",
            sql::ident(&ms.table),
            sql::ident(&m.table)
        ));
    }
    if parts.is_empty() {
        parts.push(format!(
            "SELECT w.{pkind} AS kind, w.{pid} AS id FROM {} w WHERE 1 = 0",
            sql::ident(&ms.table)
        ));
    }
    let after_cond = if after.is_some() {
        " WHERE h.id > :after_id"
    } else {
        ""
    };
    let text = format!(
        "SELECT h.kind, h.id FROM ({}) h{after_cond} ORDER BY h.id LIMIT {limit}",
        parts.join(" UNION ")
    );
    let (sql, binds) = bind(&text, d, |name| {
        let (source, value, ty) = match name {
            "tenant" => (Source::Tenant, Some(tenant.clone()), ColumnType::Id),
            n if n.starts_with("clock_") => clock_bind(n, clock)?,
            "now" => (
                Source::Now,
                Some(Value::Int(now)),
                ColumnType::Scalar {
                    scalar: Scalar::Timestamp,
                },
            ),
            "record" => (
                Source::Query {
                    name: "record".into(),
                },
                Some(id.clone()),
                ColumnType::Id,
            ),
            "after_id" => (
                Source::Query {
                    name: "after_id".into(),
                },
                after.cloned(),
                ColumnType::Id,
            ),
            other => return Err(missing(other)),
        };
        Ok(Bind { source, value, ty })
    })?;
    let columns = vec![
        PlanColumn {
            name: "kind".into(),
            model: ms.name.clone(),
            field: "principal".into(),
            ty: ColumnType::PrincipalKind,
            masked: false,
        },
        PlanColumn {
            name: "id".into(),
            model: ms.name.clone(),
            field: "principal".into(),
            ty: ColumnType::Id,
            masked: false,
        },
    ];
    Ok(Plan {
        dialect: d,
        sql,
        binds,
        columns,
    })
}

/// One thing an explanation checks on the record: the tenant guard, or one
/// alternative of a rule's allow or deny, as a plan returning one row when it
/// holds.
#[derive(Clone, Debug)]
pub struct Step {
    /// `guard`, `allow` or `deny`.
    pub kind: String,
    /// The rule it belongs to: `record` (the action's), or `field` (a field
    /// action's own rule, which applies on top of the record's).
    pub part: String,
    pub rule: String,
    pub plan: Plan,
}

/// The decision steps add up to, given whether each holds: the guard, an
/// allow of every rule that applies, and no deny. The same decision the
/// check plan makes.
pub fn verdict<'a>(steps: impl IntoIterator<Item = (&'a Step, bool)>) -> bool {
    let (mut guard, mut deny) = (false, false);
    let mut allowed: BTreeMap<&str, bool> = BTreeMap::new();
    for (step, holds) in steps {
        match step.kind.as_str() {
            "guard" => guard = holds,
            "allow" => *allowed.entry(step.part.as_str()).or_default() |= holds,
            _ => deny |= holds,
        }
    }
    guard && !deny && allowed.contains_key("record") && allowed.values().all(|a| *a)
}

/// Why a decision comes out as it does: the tenant guard, and each policy
/// that allows or denies the target, as [`Step`]s; [`verdict`] adds them up.
/// A rule that allows nothing has one allow step that never holds.
pub fn explain_plans(
    schema: &Schema,
    model: &str,
    id: &Value,
    target: &Target,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Vec<Step>, String> {
    let m = schema
        .models
        .get(model)
        .ok_or_else(|| format!("unknown model `{model}`"))?;
    known(schema, model, target)?;
    let roles = ctx.plan_roles(schema);
    let resolve = |name: &str| request_bind(ctx, "record", id, name);
    let table = sql::ident(&m.table);
    let plan = |cond: String| -> Result<Plan, String> {
        let (sql, binds) = bind(
            &format!("SELECT 1 FROM {table} t WHERE t.id = :record AND ({cond})"),
            d,
            resolve,
        )?;
        Ok(Plan {
            dialect: d,
            sql,
            binds,
            columns: Vec::new(),
        })
    };
    let member = if ctx.admitted(schema) || m.scope == crate::schema::Scope::Global {
        "1 = 1"
    } else {
        "1 = 0"
    };
    let member = match ctx.reach_sql(model, target, "t", d) {
        Some(c) => format!("{member} AND ({c})"),
        None => member.to_string(),
    };
    // Who passed: a member, or the platform role a rule names.
    let who = match (
        ctx.member,
        schema
            .platform_roles()
            .into_iter()
            .find(|r| ctx.platform_roles.contains(r)),
    ) {
        (false, Some(r)) => format!("the caller holds the platform role {r}"),
        _ => "the caller a member".to_string(),
    };
    let guard = if ctx.scopes.is_some() {
        format!("the record is in the request tenant, {who}, and the token allows the action")
    } else {
        format!("the record is in the request tenant, and {who}")
    };
    let mut out = vec![Step {
        kind: "guard".into(),
        part: "record".into(),
        rule: guard,
        plan: plan(format!(
            "{member} AND {}",
            sql::guard_on(schema, model, "t")
        ))?,
    }];
    // A field action needs its record action too, and its own rule where
    // it has one; the record's rule always applies.
    let rules = match target {
        Target::Field(_, fa) => vec![
            ("record", m.access.action(fa.as_action()), true),
            ("field", m.access.rule(target), false),
        ],
        _ => vec![("record", m.access.rule(target), true)],
    };
    for (part, rule, needed) in rules {
        let Some(rule) = rule else {
            if needed {
                out.push(Step {
                    kind: "allow".into(),
                    part: part.into(),
                    rule: "no rule allows it".into(),
                    plan: plan("1 = 0".into())?,
                });
            }
            continue;
        };
        if rule.allow.is_none() {
            out.push(Step {
                kind: "allow".into(),
                part: part.into(),
                rule: "no rule allows it".into(),
                plan: plan("1 = 0".into())?,
            });
        }
        for (kind, p) in [("allow", &rule.allow), ("deny", &rule.deny)] {
            let Some(p) = p else { continue };
            let alternatives = match p {
                crate::policy::Pred::Or { args } => args.clone(),
                p => vec![p.clone()],
            };
            for a in alternatives {
                out.push(Step {
                    kind: kind.into(),
                    part: part.into(),
                    rule: a.to_string(),
                    plan: plan(sql::pred_on(schema, model, &a, Some(&roles), d, "t"))?,
                });
            }
        }
    }
    Ok(out)
}

pub(crate) fn missing(name: &str) -> String {
    format!("the plan needs `:{name}`, and nothing supplies it")
}

/// The type of a query's own parameter: that of the column it filters on
/// (`:f2`, `:f2_0`, at the end of the filter's path) or sorts on
/// (`:after_sort`), an id (`:after_id`), or a word to find (`:s0`).
fn query_type(
    schema: &Schema,
    q: &ListQuery,
    l: &list::ListSql,
    name: &str,
) -> Result<ColumnType, String> {
    if let Some((_, c)) = l.compared.iter().find(|(n, _)| n == name) {
        return column_type(schema, c);
    }
    let field = match name {
        "after_id" => return Ok(ColumnType::Id),
        "parents" => {
            return Ok(ColumnType::Scalar {
                scalar: Scalar::Text,
            })
        }
        _ if q.search.is_some()
            && name
                .strip_prefix('s')
                .is_some_and(|n| n.parse::<usize>().is_ok()) =>
        {
            return Ok(ColumnType::Scalar {
                scalar: Scalar::Text,
            })
        }
        "after_sort" => q.sort.as_ref().map(|s| s.field.as_str()),
        _ => name
            .strip_prefix('f')
            .and_then(|n| n.split('_').next()?.parse::<usize>().ok())
            .and_then(|i| q.filters.get(i))
            .map(|f| f.field.as_str()),
    };
    let field = field.ok_or_else(|| format!("no type for the parameter `:{name}`"))?;
    if field == "id" {
        return Ok(ColumnType::Id);
    }
    let column = list::Column {
        name: field.into(),
        model: q.model.clone(),
        field: field.into(),
        masked: false,
    };
    column_type(schema, &column)
}

/// `sql` with each `:name` replaced by a numbered placeholder, and what to
/// bind to each. A name used twice shares one placeholder.
pub(crate) fn bind(
    sql: &str,
    d: Dialect,
    resolve: impl Fn(&str) -> Result<Bind, String>,
) -> Result<(String, Vec<Bind>), String> {
    let names = RefCell::new(Vec::<String>::new());
    let binds = RefCell::new(Vec::new());
    let error = RefCell::new(None);
    let out = list::substitute(sql, |name| {
        let mut names = names.borrow_mut();
        let i = match names.iter().position(|n| n == name) {
            Some(i) => i,
            None => {
                let b = match resolve(name) {
                    Ok(b) => b,
                    Err(e) => {
                        error.borrow_mut().get_or_insert(e);
                        return None;
                    }
                };
                binds.borrow_mut().push(b);
                names.push(name.to_string());
                names.len() - 1
            }
        };
        Some(match d {
            Dialect::Sqlite => format!("?{}", i + 1),
            Dialect::Postgres => format!("${}", i + 1),
        })
    });
    if let Some(e) = error.into_inner() {
        return Err(e);
    }
    Ok((out, binds.into_inner()))
}

pub(crate) fn column_type(schema: &Schema, c: &list::Column) -> Result<ColumnType, String> {
    if c.field == "id" {
        return Ok(ColumnType::Id);
    }
    if c.field == list::COUNTED {
        let scalar = Scalar::BigInt;
        return Ok(ColumnType::Scalar { scalar });
    }
    let ty = schema
        .models
        .get(&c.model)
        .and_then(|m| m.fields.get(&c.field))
        .map(|f| &f.ty);
    Ok(match ty {
        Some(FieldType::Scalar { scalar }) => ColumnType::Scalar { scalar: *scalar },
        Some(FieldType::Enum { .. }) => ColumnType::Enum,
        Some(FieldType::PrincipalRef) if c.name.ends_with("_kind") => ColumnType::PrincipalKind,
        Some(FieldType::Ref { .. } | FieldType::PrincipalRef) => ColumnType::Id,
        Some(FieldType::Roles) => ColumnType::Roles,
        Some(FieldType::Many { .. }) | None => {
            return Err(format!("no column type for {}.{}", c.model, c.field))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const READ: Target = Target::Action(Action::Read);

    fn schema() -> Schema {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        crate::project::load(&dir).unwrap().schema.unwrap()
    }

    fn ctx(member: bool) -> AccessContext {
        AccessContext {
            caller: Caller {
                kind: "user".into(),
                id: Value::Int(12),
            },
            tenant: Some(Value::Int(1)),
            member,
            roles: ["editor".to_string()].into(),
            scopes: None,
            scoped_records: Vec::new(),
            now: 1_700_000_000,
            clock: Default::default(),
            platform_roles: BTreeSet::new(),
            context: Default::default(),
        }
    }

    fn q(json: &str) -> ListQuery {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_search_and_a_total_depend_on_their_values() {
        let (s, d) = (schema(), Dialect::Postgres);
        let list = q(r#"{"model":"Project","filters":[{"field":"id","op":"eq","value":"a"}]}"#);
        let search = q(r#"{"model":"Project","search":"roof"}"#);
        let plan = |q| list_plan(&s, q, &ctx(true), d).unwrap();
        assert!(!plan(&list).depends_on_values());
        assert!(plan(&search).depends_on_values());
        assert!(count_plan(&s, &list, &ctx(true), d)
            .unwrap()
            .depends_on_values());
        let id = Value::Text("a".into());
        let check = check_plan(&s, "Project", &id, Action::Read, &ctx(true), d);
        assert!(!check.unwrap().depends_on_values());
    }

    #[test]
    fn a_table_as_a_caller_reads_it_keeps_its_rules_and_masks() {
        let s = schema();
        let plan = |member| table_plan(&s, "Project", &ctx(member), Dialect::Postgres).unwrap();
        let p = plan(true);
        let l = list_plan(
            &s,
            &q(r#"{"model":"Project"}"#),
            &ctx(true),
            Dialect::Postgres,
        )
        .unwrap();
        let masked = |p: &Plan| {
            let masked = p.columns.iter().filter(|c| c.masked);
            masked.map(|c| c.field.clone()).collect::<Vec<_>>()
        };
        assert_eq!(masked(&p), masked(&l));
        assert!(masked(&p).contains(&"budget".to_string()));
        let fields = &s.models["Project"].fields;
        for c in p.columns.iter().filter(|c| c.field != "id") {
            assert!(c
                .name
                .starts_with(fields[&c.field].column.trim_end_matches("_id")));
        }
        assert!(!p.sql.contains("LIMIT") && !p.sql.contains("ORDER BY t.id"));
        assert!(plan(false).sql.ends_with("WHERE 1 = 0"), "a stranger");
        let text = placeholders("a = $1 AND b = '$1' AND c = $12", Dialect::Postgres, |n| {
            format!("<{n}>")
        });
        assert_eq!(text, "a = <1> AND b = '$1' AND c = <12>");
    }

    /// An action of the app's own declares request attributes, which rules
    /// test with `==`, `!=` and `like`; the plans, the evaluator and Cedar
    /// agree on them, and an absent attribute is empty.
    #[test]
    fn request_attributes_decide_where_rules_test_them() {
        let src = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let sources = [
            src(
                "schema/app.cedarschema",
                "@tenant entity Shop { name: String, @creator admin: Role, member: Role };\n\
                 entity Line in [Shop] { shop: Shop };\n\
                 action \"publish\" appliesTo { principal: [Human], resource: [Line], context: { subtopic: String } };",
            ),
            src(
                "schema/app.cedar",
                r#"permit (principal, action == Action::"publish", resource is Line) when { principal in resource.shop.member && context.subtopic like "telemetry/*" };
                   permit (principal, action == Action::"publish", resource is Line) when { principal in resource.shop.admin && context.subtopic != "x*y" };"#,
            ),
        ];
        let c = crate::schema::compile_for(&sources, crate::Runtime::Atom);
        let s = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        assert_eq!(
            s.context["publish"],
            BTreeSet::from(["subtopic".to_string()])
        );

        let ctx = |roles: &[&str], subtopic: Option<&str>| AccessContext {
            caller: Caller {
                kind: "human".into(),
                id: Value::Text("0b1c6a3e-5f0e-4d8e-9f39-6f1a1b2c3d4e".into()),
            },
            tenant: Some(Value::Text("7c9e6679-7425-40de-944b-e07fc1f90ae7".into())),
            member: true,
            roles: roles.iter().map(|r| r.to_string()).collect(),
            scopes: None,
            scoped_records: Vec::new(),
            now: 1_700_000_000,
            clock: Default::default(),
            platform_roles: BTreeSet::new(),
            context: subtopic
                .map(|v| ("subtopic".to_string(), v.to_string()))
                .into_iter()
                .collect(),
        };
        let id = Value::Text("1f0e6d3a-0000-4000-8000-000000000001".into());
        let publish = Target::Custom("publish".into());
        let plan = |c: &AccessContext| {
            check_target_plan(&s, "Line", &id, &publish, c, Dialect::Postgres)
                .unwrap()
                .sql
        };
        for (roles, subtopic, open) in [
            (&["member"][..], Some("telemetry/temp"), true),
            (&["member"], Some("control"), false),
            (&["member"], None, false),
            (&["admin"], Some("control"), true),
            (&["admin"], Some("x*y"), false),
            (&["admin"], None, true),
        ] {
            let sql = plan(&ctx(roles, subtopic));
            // Folded: the attribute tests are constants, so a closed plan is
            // the guard and nothing the rules allow.
            assert_eq!(
                !sql.contains("(1 = 0)") && !sql.ends_with("1 = 0"),
                open,
                "{roles:?} {subtopic:?}: {sql}"
            );
        }

        // The test cases file, as an app writes it.
        let case = |who: &str, subtopic: Option<&str>, expect: bool| {
            let context = subtopic
                .map(|v| format!("context = {{ subtopic = {v:?} }}\n"))
                .unwrap_or_default();
            format!("[[case]]\ncaller = {who:?}\ntenant = 1\nmodel = \"Line\"\nid = 10\naction = \"publish\"\n{context}expect = {expect}\n\n")
        };
        let text = [
            "now = 1700000000\n[fixtures]\nShop = [{ id = 1, name = \"Acme\" }]\nHuman = [{ id = 5 }, { id = 6 }]\n\
             Membership = [{ id = 1, shop = 1, principal = \"human:5\", roles = [\"member\"] }, { id = 2, shop = 1, principal = \"human:6\", roles = [\"admin\"] }]\n\
             Line = [{ id = 10, shop = 1 }]\n\n"
                .to_string(),
            case("human:5", Some("telemetry/temp"), true),
            case("human:5", Some("control"), false),
            case("human:5", None, false),
            case("human:6", Some("control"), true),
            case("human:6", Some("x*y"), false),
        ]
        .concat();
        let suite =
            crate::cases::parse(&s, "app.tests.toml", &text).unwrap_or_else(|d| panic!("{d:?}"));
        assert_eq!(suite.cases.len(), 5);
        for r in crate::cases::run(&s, &suite) {
            assert!(
                r.passed,
                "{} {:?}: evaluator {}, Cedar {} {:?}",
                r.case.caller, r.case.context, r.decision.allowed, r.cedar.allowed, r.cedar.errors
            );
        }
    }

    /// A platform role named in a rule lets its holder past the tenant's
    /// guard without being a member; the rules then decide, the same in the
    /// plans, the evaluator, Cedar and the prover. Callers holding none, or
    /// one no rule names, stay outside.
    #[test]
    fn platform_roles_pass_the_guard_where_rules_name_them() {
        let src = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let sources = [
            src(
                "schema/app.cedarschema",
                "@tenant entity Shop { name: String, @creator admin: Role, member: Role };\n\
                 entity Note in [Shop] { shop: Shop, body: String };",
            ),
            src(
                "schema/app.cedar",
                r#"permit (principal, action == Action::"read", resource is Note) when { principal in resource.shop.member };
                   permit (principal, action in [Action::"read", Action::"delete"], resource is Note) when { context.platform_roles.contains("atom-admin") };"#,
            ),
        ];
        let c = crate::schema::compile_for(&sources, crate::Runtime::Atom);
        let s = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        assert_eq!(
            s.platform_roles(),
            BTreeSet::from(["atom-admin".to_string()])
        );
        let outsider = |platform: &[&str]| AccessContext {
            caller: Caller {
                kind: "human".into(),
                id: Value::Text("0b1c6a3e-5f0e-4d8e-9f39-6f1a1b2c3d4e".into()),
            },
            tenant: Some(Value::Text("7c9e6679-7425-40de-944b-e07fc1f90ae7".into())),
            member: false,
            roles: BTreeSet::new(),
            scopes: None,
            scoped_records: Vec::new(),
            now: 1_700_000_000,
            clock: Default::default(),
            platform_roles: platform.iter().map(|r| r.to_string()).collect(),
            context: Default::default(),
        };
        let id = Value::Text("1f0e6d3a-0000-4000-8000-000000000001".into());
        let check = |ctx: &AccessContext, a: Action| {
            check_plan(&s, "Note", &id, a, ctx, Dialect::Postgres)
                .unwrap()
                .sql
        };
        let admin = outsider(&["atom-admin"]);
        assert!(admin.admitted(&s));
        // The rules fold to the tenant check alone: the admin reads the note.
        let read = check(&admin, Action::Read);
        assert!(
            !read.contains("1 = 0") && read.contains(r#"t."shop_id" = $2"#),
            "{read}"
        );
        assert!(
            check(&admin, Action::Update).contains("1 = 0"),
            "no rule lets it update"
        );
        let nobody = outsider(&[]);
        assert!(!nobody.admitted(&s) && check(&nobody, Action::Read).contains("1 = 0"));
        let other = outsider(&["domain-creator"]);
        assert!(
            !other.admitted(&s),
            "a platform role no rule names opens nothing"
        );

        // The evaluator and Cedar agree, through the test cases' runner.
        let world: crate::eval::World = serde_json::from_value(serde_json::json!({
            "records": {
                "Shop": { "1": { "name": "Acme" } },
                "Note": { "10": { "shop": 1, "body": "hi" } },
                "Human": { "5": { "name": "ada" } }
            }
        }))
        .unwrap();
        let case = |platform: &[&str], action: Action, expect: bool| crate::cases::Case {
            caller: "human:5".into(),
            tenant: Some(1),
            model: "Note".into(),
            id: 10,
            action,
            field: None,
            custom: None,
            expect,
            why: None,
            platform_roles: platform.iter().map(|r| r.to_string()).collect(),
            context: Default::default(),
        };
        let suite = crate::cases::Suite {
            now: 1_700_000_000,
            world,
            lists: Vec::new(),
            calls: Vec::new(),
            cases: vec![
                case(&["atom-admin"], Action::Read, true),
                case(&["atom-admin"], Action::Delete, true),
                case(&["atom-admin"], Action::Update, false),
                case(&[], Action::Read, false),
                case(&["domain-creator"], Action::Read, false),
            ],
        };
        for r in crate::cases::run(&s, &suite) {
            assert!(
                r.passed,
                "{:?} as {:?}: evaluator {}, Cedar {} {:?}",
                r.case.action,
                r.case.platform_roles,
                r.decision.allowed,
                r.cedar.allowed,
                r.cedar.errors
            );
        }
    }

    /// A record whose tenant is optional and unset is outside any tenant: a
    /// request with no tenant reaches it as the rules allow, a request in a
    /// tenant never does, and a request with no tenant reaches nothing inside
    /// one. Plans, the evaluator and Cedar agree.
    #[test]
    fn records_outside_any_tenant_are_reached_by_requests_with_none() {
        let src = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let sources = [
            src(
                "schema/app.cedarschema",
                "@tenant entity Shop { name: String, @creator admin: Role, member: Role };\n\
                 entity Note in [Shop] { shop?: Shop, author: Human, body: String };",
            ),
            src(
                "schema/app.cedar",
                r#"permit (principal, action == Action::"read", resource is Note) when { resource.author == principal };"#,
            ),
        ];
        let c = crate::schema::compile_for(&sources, crate::Runtime::Atom);
        let s = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        assert!(s.may_be_outside(&s.models["Note"]));
        let ctx = AccessContext {
            caller: Caller {
                kind: "human".into(),
                id: Value::Text("0b1c6a3e-5f0e-4d8e-9f39-6f1a1b2c3d4e".into()),
            },
            tenant: None,
            member: false,
            roles: BTreeSet::new(),
            scopes: None,
            scoped_records: Vec::new(),
            now: 1_700_000_000,
            clock: Default::default(),
            platform_roles: BTreeSet::new(),
            context: Default::default(),
        };
        assert!(ctx.admitted(&s), "no tenant, none to be a member of");
        let id = Value::Text("1f0e6d3a-0000-4000-8000-000000000001".into());
        let read = check_plan(&s, "Note", &id, Action::Read, &ctx, Dialect::Postgres)
            .unwrap()
            .sql;
        assert!(
            read.contains(r#"IS NULL AND t."shop_id" IS NULL"#),
            "{read}"
        );

        let world: crate::eval::World = serde_json::from_value(serde_json::json!({
            "records": {
                "Shop": { "1": { "name": "Acme" } },
                "Human": { "5": { "name": "ada" }, "6": { "name": "bob" } },
                "Note": {
                    "10": { "author": 5, "body": "mine, outside" },
                    "11": { "shop": 1, "author": 5, "body": "mine, in Acme" },
                    "12": { "author": 6, "body": "bob's, outside" }
                },
                "Membership": { "1": { "shop": 1, "principal": { "model": "Human", "id": 5 }, "roles": ["member"] } }
            }
        }))
        .unwrap();
        let case = |tenant: Option<i64>, id: i64, expect: bool| crate::cases::Case {
            caller: "human:5".into(),
            tenant,
            model: "Note".into(),
            id,
            action: Action::Read,
            field: None,
            custom: None,
            expect,
            why: None,
            platform_roles: Vec::new(),
            context: Default::default(),
        };
        let suite = crate::cases::Suite {
            now: 1_700_000_000,
            world,
            lists: Vec::new(),
            calls: Vec::new(),
            cases: vec![
                case(None, 10, true),
                case(None, 11, false),
                case(None, 12, false),
                case(Some(1), 10, false),
                case(Some(1), 11, true),
            ],
        };
        for r in crate::cases::run(&s, &suite) {
            assert!(
                r.passed,
                "note {} in {:?}: evaluator {}, Cedar {} {:?}",
                r.case.id, r.case.tenant, r.decision.allowed, r.cedar.allowed, r.cedar.errors
            );
        }
    }

    #[test]
    fn binds_every_parameter_to_a_numbered_placeholder() {
        let s = schema();
        let q = q(
            r#"{"model":"Project","filters":[{"field":"status","op":"eq","value":"active"}],"sort":{"field":"name"},"after":{"sort":"Launch","id":100}}"#,
        );
        let p = list_plan(&s, &q, &ctx(true), Dialect::Sqlite).unwrap();
        assert!(
            !p.sql.contains(":after_sort") && !p.sql.contains(":tenant") && !p.sql.contains(":f0"),
            "{}",
            p.sql
        );
        assert!(p.sql.contains("?1"), "{}", p.sql);
        // `:after_sort` appears twice in the SQL but is bound once.
        let after: Vec<_> = p
            .binds
            .iter()
            .filter(|b| {
                b.source
                    == Source::Query {
                        name: "after_sort".into(),
                    }
            })
            .collect();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].value, Some(Value::Text("Launch".into())));
        assert!(p
            .binds
            .iter()
            .any(|b| b.source == Source::Tenant && b.value == Some(Value::Int(1))));
        let pg = list_plan(&s, &q, &ctx(true), Dialect::Postgres).unwrap();
        assert!(
            pg.sql.contains("$1") && !pg.sql.contains("?1"),
            "{}",
            pg.sql
        );
    }

    #[test]
    fn a_non_member_gets_no_record_inside_the_tenant() {
        let s = schema();
        let q = q(r#"{"model":"Task","joins":["project"]}"#);
        let out = list_plan(&s, &q, &ctx(false), Dialect::Sqlite).unwrap();
        assert!(out.sql.contains("WHERE (1 = 0)"), "{}", out.sql);
        assert!(
            out.sql.contains("AND (1 = 0 AND ("),
            "the join is closed too: {}",
            out.sql
        );
        let member = list_plan(&s, &q, &ctx(true), Dialect::Sqlite).unwrap();
        assert!(!member.sql.contains("1 = 0"), "{}", member.sql);
    }

    #[test]
    fn a_role_holds_the_roles_it_includes() {
        let s = schema();
        let q = q(r#"{"model":"Project"}"#);
        let plan = |roles: &[&str]| {
            let mut c = ctx(true);
            c.roles = roles.iter().map(|r| r.to_string()).collect();
            list_plan(&s, &q, &c, Dialect::Sqlite).unwrap().sql
        };
        // admin includes editor, which includes viewer.
        assert_eq!(plan(&["admin"]), plan(&["admin", "editor", "viewer"]));
        assert_ne!(
            plan(&["admin"]),
            plan(&[]),
            "the roles admin includes are not ignored"
        );
    }

    #[test]
    fn columns_carry_their_types() {
        let s = schema();
        let p = list_plan(
            &s,
            &q(r#"{"model":"Project"}"#),
            &ctx(true),
            Dialect::Postgres,
        )
        .unwrap();
        let ty = |n: &str| p.columns.iter().find(|c| c.name == n).unwrap().ty;
        assert_eq!(ty("id"), ColumnType::Id);
        assert_eq!(ty("owner"), ColumnType::Id);
        assert_eq!(ty("status"), ColumnType::Enum);
        assert_eq!(
            ty("budget"),
            ColumnType::Scalar {
                scalar: Scalar::Money
            }
        );
        assert!(
            p.columns.iter().any(|c| c.masked),
            "budget has a read rule of its own"
        );
    }

    #[test]
    fn binds_carry_their_types() {
        let s = schema();
        let q = q(
            r#"{"model":"Project","filters":[{"field":"status","op":"eq","value":"active"},{"field":"owner","op":"in","values":[7,8]}],"sort":{"field":"name"},"after":{"sort":"Launch","id":100}}"#,
        );
        let p = list_plan(&s, &q, &ctx(true), Dialect::Postgres).unwrap();
        let ty = |source: Source| p.binds.iter().find(|b| b.source == source).map(|b| b.ty);
        let query = |name: &str| ty(Source::Query { name: name.into() });
        assert_eq!(ty(Source::Tenant), Some(ColumnType::Id));
        assert_eq!(query("f0"), Some(ColumnType::Enum));
        assert_eq!(
            query("f1_1"),
            Some(ColumnType::Id),
            "each value of an `in` is typed"
        );
        assert_eq!(
            query("after_sort"),
            Some(ColumnType::Scalar {
                scalar: Scalar::Text
            })
        );
        assert_eq!(query("after_id"), Some(ColumnType::Id));
    }

    #[test]
    fn on_atom_ids_are_uuids_stored_as_atom_stores_them() {
        let s = atom_schema();
        let pg = crate::sql::ddl(&s, Dialect::Postgres);
        assert!(
            pg.contains("id UUID PRIMARY KEY DEFAULT gen_random_uuid()"),
            "{pg}"
        );
        assert!(
            pg.contains(r#""author_id" UUID NOT NULL"#),
            "references are UUIDs too: {pg}"
        );
        let lite = crate::sql::ddl(&s, Dialect::Sqlite);
        assert!(
            lite.contains("id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex("),
            "{lite}"
        );
        assert!(lite.contains(r#""author_id" BLOB NOT NULL"#), "{lite}");
        // A cursor may carry a UUID.
        let q = q(r#"{"model":"Note","after":{"id":"0b1c6a3e-5f0e-4d8e-9f39-6f1a1b2c3d4e"}}"#);
        let p = list_plan(&s, &q, &ctx(true), Dialect::Postgres).unwrap();
        let after = p
            .binds
            .iter()
            .find(|b| {
                b.source
                    == Source::Query {
                        name: "after_id".into(),
                    }
            })
            .unwrap();
        assert_eq!(
            after.value,
            Some(Value::Text("0b1c6a3e-5f0e-4d8e-9f39-6f1a1b2c3d4e".into()))
        );
    }

    /// A project compiled for Atom: Atom's callers (`Human`, `Device`, `ServiceAccount`) are
    /// built in, each a table registered in Atom's `principals`; the tenant
    /// is Atom's `tenants`.
    fn atom_schema() -> Schema {
        let schema = r#"
            @tenant
            entity Tenant { name: String, @includes("member") admin: Role, member: Role };
            entity Human { email?: String };
            entity Device { serial: String };
            entity Note in [Tenant] { body: String, author: Human };
        "#;
        let policies = r#"
            permit (principal, action == Action::"read", resource is Human)
            when { resource has tenant && principal in resource.tenant.member };
            permit (principal, action == Action::"read", resource is Human)
            when { resource == principal };
            permit (principal, action == Action::"read", resource is Note)
            when { principal in resource.tenant.member || resource.author == principal };
        "#;
        let sources = [
            crate::Source {
                name: "schema/app.cedarschema".into(),
                text: schema.into(),
            },
            crate::Source {
                name: "schema/app.cedar".into(),
                text: policies.into(),
            },
        ];
        let c = crate::schema::compile_for(&sources, crate::Runtime::Atom);
        c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics))
    }

    #[test]
    fn on_atom_callers_are_registered_tables_of_their_own() {
        let s = atom_schema();
        let kinds: Vec<String> = s
            .principal_kinds()
            .iter()
            .map(|k| k.as_str().to_string())
            .collect();
        assert_eq!(
            kinds,
            [
                "agent",
                "application",
                "device",
                "human",
                "service",
                "workload"
            ],
            "Atom's callers, not Proton's"
        );
        assert_eq!(s.models["Human"].logins, ["password", "oauth"]);
        assert_eq!(s.models["Membership"].table, "tenant_memberships");
        assert_eq!(s.models["Tenant"].table, "tenants");

        let ddl = crate::sql::ddl(&s, Dialect::Postgres);
        for want in [
            // Proton generates the tables policies see: the registry first.
            r#"CREATE TABLE "principals" (
  id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  "kind" TEXT NOT NULL CHECK ("kind" IN ('agent', 'application', 'device', 'human', 'service', 'workload')),
  UNIQUE (id, "kind")"#,
            r#"CREATE TABLE "tenants" ("#,
            r#""alias" TEXT CHECK ("alias" ~ '^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$')"#,
            r#""status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'inactive', 'frozen', 'deleted'))"#,
            r#""managed_by" TEXT"#,
            // Unique among the live rows; a global caller counts as its own tenant.
            r#"CREATE UNIQUE INDEX "tenants_alias_live" ON "tenants" ("alias") WHERE "deleted_at" IS NULL;"#,
            r#"CREATE UNIQUE INDEX "human_external_id_live" ON "human" ("external_id", COALESCE("tenant_id", '00000000-0000-0000-0000-000000000000'::uuid)) WHERE "deleted_at" IS NULL;"#,
            r#"CREATE UNIQUE INDEX "human_name_live" ON "human" ("name", COALESCE("tenant_id", '00000000-0000-0000-0000-000000000000'::uuid)) WHERE "deleted_at" IS NULL;"#,
            r#""updated_at" TIMESTAMPTZ"#,
            r#"CREATE TABLE "tenant_memberships" ("#,
            // Only the tenant's roles.
            r#""roles" TEXT[] NOT NULL DEFAULT '{}' CHECK ("roles" <@ ARRAY['admin', 'member']::text[])"#,
            r#"FOREIGN KEY ("principal_id", "principal_kind") REFERENCES "principals" (id, "kind") ON DELETE CASCADE"#,
            r#"UNIQUE ("tenant_id", "principal_id")"#,
            r#"CREATE TABLE "human" (
  id UUID PRIMARY KEY,"#,
            r#""kind" TEXT NOT NULL DEFAULT 'human' CHECK ("kind" = 'human')"#,
            r#"FOREIGN KEY (id, "kind") REFERENCES "principals" (id, "kind") ON DELETE CASCADE"#,
            r#""name" TEXT NOT NULL"#,
            r#""status" TEXT NOT NULL DEFAULT 'active' CHECK ("status" IN ('active', 'inactive', 'suspended'))"#,
            r#""deleted_at" TIMESTAMPTZ"#,
            r#"FOREIGN KEY ("tenant_id") REFERENCES "tenants" (id) ON DELETE CASCADE"#,
            // A person may be global, so a note's author is not tied to its tenant.
            r#"FOREIGN KEY ("author_id") REFERENCES "human" (id)"#,
            r#"CREATE VIEW "principal_info" AS"#,
            r#"FROM "human" t
UNION ALL
SELECT"#,
        ] {
            assert!(ddl.contains(want), "{want}\n---\n{ddl}");
        }
        let lite = crate::sql::ddl(&s, Dialect::Sqlite);
        assert!(
            lite.contains(
                r#"CREATE TABLE "device" (
  id BLOB PRIMARY KEY,"#
            ),
            "{lite}"
        );

        let users = list_plan(
            &s,
            &q(r#"{"model":"Human"}"#),
            &ctx(true),
            Dialect::Postgres,
        )
        .unwrap();
        assert!(
            users.sql.contains(r#"t."deleted_at" IS NULL"#),
            "{}",
            users.sql
        );
    }

    #[test]
    fn a_field_the_model_does_not_have_is_refused() {
        let s = atom_schema();
        let caller = ctx(true);
        let id = Value::Text("0b1c6a3e-5f0e-4d8e-9f39-6f1a1b2c3d4e".into());
        let unknown = Target::Field("nonexistent".into(), crate::policy::FieldAction::Read);
        let err =
            check_target_plan(&s, "Human", &id, &unknown, &caller, Dialect::Postgres).unwrap_err();
        assert_eq!(err, "`Human` has no field `nonexistent`");
        assert!(explain_plans(&s, "Human", &id, &unknown, &caller, Dialect::Postgres).is_err());
        let name = Target::Field("name".into(), crate::policy::FieldAction::Read);
        assert!(check_target_plan(&s, "Human", &id, &name, &caller, Dialect::Postgres).is_ok());
    }

    #[test]
    fn on_atom_the_caller_is_one_of_the_projects_kinds() {
        let s = atom_schema();
        // A member holding no role: only the rules that name the caller apply.
        let mut caller = ctx(true);
        caller.roles.clear();
        caller.caller = Caller {
            kind: "human".into(),
            id: Value::Text("0b1c6a3e-5f0e-4d8e-9f39-6f1a1b2c3d4e".into()),
        };
        // The caller's kind and id, wherever the plan binds them.
        let at = |p: &Plan| {
            let n = |f: fn(&Source) -> bool| p.binds.iter().position(|b| f(&b.source)).unwrap() + 1;
            (
                n(|s| matches!(s, Source::CallerKind)),
                n(|s| matches!(s, Source::Caller)),
            )
        };
        let me = list_plan(&s, &q(r#"{"model":"Human"}"#), &caller, Dialect::Postgres).unwrap();
        assert!(!me.sql.contains("1 = 0"), "{}", me.sql);
        let (kind, id) = at(&me);
        assert!(
            me.sql
                .contains(&format!("('human' = ${kind} AND t.id = ${id})")),
            "a person reads itself: {}",
            me.sql
        );
        let notes = list_plan(&s, &q(r#"{"model":"Note"}"#), &caller, Dialect::Postgres).unwrap();
        let (kind, id) = at(&notes);
        assert!(
            notes
                .sql
                .contains(&format!(r#"('human' = ${kind} AND t."author_id" = ${id})"#)),
            "{}",
            notes.sql
        );
    }

    #[test]
    fn login_is_for_principals_and_known_ways() {
        let compile = |schema: &str| {
            let sources = [crate::Source {
                name: "schema/app.cedarschema".into(),
                text: schema.into(),
            }];
            crate::schema::compile_for(&sources, crate::Runtime::Atom).diagnostics
        };
        let codes = |ds: Vec<crate::Diagnostic>| ds.into_iter().map(|d| d.code).collect::<Vec<_>>();
        assert_eq!(
            codes(compile(
                r#"@login("password") entity Note { body: String };"#
            )),
            ["P0173"]
        );
        assert_eq!(
            codes(compile(
                r#"@principal @login("pasword") entity Sensor { serial: String };"#
            )),
            ["P0172"]
        );
        // Proton's `User` is not a caller on Atom.
        assert_eq!(
            codes(compile(r#"entity User { email: String };"#)),
            ["P0174"]
        );
        assert_eq!(
            codes(compile(
                "@tenant entity Shop { name: String, owner: Role, clerk: Role };"
            )),
            ["P0175"],
            "which of them who starts a shop gets"
        );
        // A tenant may hold what the app needs; Atom adds its alias and status.
        assert!(
            compile(r#"@tenant entity Shop { name: String, plan: String, admin: Role };"#)
                .is_empty()
        );
        // `Service` is the app's to use; Atom's services are `ServiceAccount`s.
        assert!(compile(r#"@indexes("name") entity Service { name: String };"#).is_empty());
        // Atom names its tenants, whether the app's tenant says so or not.
        let sources = [crate::Source {
            name: "schema/app.cedarschema".into(),
            text: "@tenant entity Shop { admin: Role };".into(),
        }];
        let s = crate::schema::compile_for(&sources, crate::Runtime::Atom)
            .schema
            .unwrap();
        assert!(s.models["Shop"].fields["name"].implicit);
    }

    #[test]
    fn pattern_errors_point_to_the_annotation() {
        let result = crate::compile(&[crate::Source {
            name: "app.cedarschema".into(),
            text: r#"entity Shop {
                @pattern("[") title: String,
                @pattern("^[a-z]+$") @default("X") slug: String
            };"#
            .into(),
        }]);
        assert!(result.schema.is_none());
        for (path, message) in [
            ("Shop.title.pattern", "unclosed character class"),
            ("Shop.slug.default", "must match @pattern"),
        ] {
            assert!(
                result
                    .diagnostics
                    .iter()
                    .any(|d| d.file.as_deref() == Some("app.cedarschema")
                        && d.path.as_deref() == Some(path)
                        && d.message.contains(message)),
                "{:?}",
                result.diagnostics
            );
        }
    }

    #[test]
    fn a_pattern_is_checked_by_the_database() {
        let sources = [crate::Source {
            name: "schema/app.cedarschema".into(),
            text: r#"entity Shop { @pattern("^[a-z0-9-]+$") @default("ok") slug: String };"#.into(),
        }];
        let mut s = crate::compile(&sources).schema.unwrap();
        let pg = crate::sql::ddl(&s, Dialect::Postgres);
        assert!(pg.contains(r#"CHECK ("slug" ~ '^[a-z0-9-]+$')"#), "{pg}");
        // SQLite has no regular expressions: its table is one any tool may
        // write, and the write plan checks the pattern.
        let lite = crate::sql::ddl(&s, Dialect::Sqlite);
        assert!(!lite.contains("REGEXP"), "{lite}");
        // Atom's own patterns (aliases, external ids) stay in SQLite's
        // tables, written without regular expressions.
        let atom = crate::schema::compile_for(
            &[crate::Source {
                name: "schema/app.cedarschema".into(),
                text: "@tenant entity Shop { admin: Role };".into(),
            }],
            crate::schema::Runtime::Atom,
        )
        .schema
        .unwrap();
        let lite = crate::sql::ddl(&atom, Dialect::Sqlite);
        assert!(!lite.contains("REGEXP"), "{lite}");
        assert!(lite.contains(r#""alias" GLOB '[a-z0-9]*'"#), "{lite}");
        assert!(lite.contains(r#""external_id" <> ''"#), "{lite}");
        let ctx = AccessContext {
            caller: Caller {
                kind: "user".into(),
                id: Value::Int(1),
            },
            tenant: None,
            member: false,
            roles: BTreeSet::new(),
            scopes: None,
            scoped_records: Vec::new(),
            now: 0,
            clock: Default::default(),
            platform_roles: BTreeSet::new(),
            context: Default::default(),
        };
        let values = |slug: &str| {
            [("slug".to_string(), Some(Value::Text(slug.into())))]
                .into_iter()
                .collect::<crate::write::Values>()
        };
        // Keep the write guard covered independently of schema validation.
        s.models["Shop"].fields["slug"].default = Some(crate::schema::Lit::Str("X".into()));
        for d in [Dialect::Sqlite, Dialect::Postgres] {
            let omitted =
                crate::write::create_plan(&s, "Shop", &Default::default(), &ctx, d).unwrap_err();
            assert_eq!(omitted, "`slug` must match ^[a-z0-9-]+$");
            let e = crate::write::create_plan(&s, "Shop", &values("Not ok"), &ctx, d).unwrap_err();
            assert_eq!(e, "`slug` must match ^[a-z0-9-]+$");
            let e = crate::write::update_plan(
                &s,
                "Shop",
                &Value::Int(1),
                &values("Not ok"),
                None,
                &ctx,
                d,
            )
            .unwrap_err();
            assert_eq!(e, "`slug` must match ^[a-z0-9-]+$");
            assert!(
                !crate::write::create_plan(&s, "Shop", &values("ok-1"), &ctx, d)
                    .is_err_and(|e| e.contains("must match"))
            );
        }
    }

    #[test]
    fn the_runtime_sets_the_times_a_record_is_written() {
        let sources = [crate::Source {
            name: "schema/app.cedarschema".into(),
            text: r#"entity Note { body: String, @created made: Long, @updated changed: Long };"#
                .into(),
        }];
        let s = crate::compile(&sources).schema.unwrap();
        let mut ctx = ctx(true);
        ctx.now = 1_700_000_000;
        let body = |extra: Option<&str>| {
            let mut v: crate::write::Values =
                [("body".to_string(), Some(Value::Text("hi".into())))]
                    .into_iter()
                    .collect();
            if let Some(f) = extra {
                v.insert(f.into(), Some(Value::Int(0)));
            }
            v
        };
        let now = |p: &Plan| {
            p.binds
                .iter()
                .filter(|b| b.value == Some(Value::Int(ctx.now)))
                .count()
        };
        for d in [Dialect::Sqlite, Dialect::Postgres] {
            for f in ["made", "changed"] {
                let e = crate::write::create_plan(&s, "Note", &body(Some(f)), &ctx, d).unwrap_err();
                assert_eq!(
                    e,
                    format!("Note.{f} is set when the record is written: leave it out")
                );
            }
            let mut new = body(None);
            new.insert("id".into(), Some(Value::Int(7)));
            let made = crate::write::create_plan(&s, "Note", &new, &ctx, d).unwrap();
            assert!(
                made.sql.contains("\"made\"") && made.sql.contains("\"changed\""),
                "{}",
                made.sql
            );
            assert_eq!(now(&made), 2, "{made:?}");
            let changed =
                crate::write::update_plan(&s, "Note", &Value::Int(1), &body(None), None, &ctx, d)
                    .unwrap();
            assert!(!changed.sql.contains("\"made\" ="), "{}", changed.sql);
            assert_eq!(now(&changed), 1, "{changed:?}");
        }
        // Rows written another way (seeds, fixtures) get the time too.
        assert!(crate::sql::ddl(&s, Dialect::Sqlite)
            .contains(r#""made" INTEGER NOT NULL DEFAULT (unixepoch())"#));
        let wrong = [crate::Source {
            name: "schema/app.cedarschema".into(),
            text: "entity Note { @created made: String };".into(),
        }];
        let d = crate::compile(&wrong).diagnostics;
        assert!(d.iter().any(|d| d.code == "P0181"), "{d:?}");
        // One count of the writes, which nobody gives a value; and `@once` is
        // for a field that can be empty.
        for wrong in [
            "entity Note { @once done: Long };",
            "entity Note { @once done?: Set<User> };",
            "entity Note { @revision version: String };",
            "entity Note { @revision version?: Long };",
            r#"entity Note { @revision @default("5") version: Long };"#,
            "entity Note { @revision a: Long, @revision b: Long };",
        ] {
            let source = crate::Source {
                name: "schema/app.cedarschema".into(),
                text: wrong.into(),
            };
            let d = crate::compile(&[source]).diagnostics;
            let code = if wrong.contains("@once") {
                "P0186"
            } else {
                "P0184"
            };
            assert!(d.iter().any(|d| d.code == code), "{wrong}: {d:?}");
        }
    }

    #[test]
    fn a_rule_reads_the_calendar_in_the_tenants_time_zone() {
        let sources = [
            crate::Source {
                name: "schema/app.cedarschema".into(),
                text: "@tenant entity Shop { admin: Role };\nentity Note in [Shop] { shop: Shop };"
                    .into(),
            },
            crate::Source {
                name: "schema/access.cedar".into(),
                text: r#"permit (principal, action == Action::"read", resource is Note)
                    when { context.weekday <= 5 && context.hour >= 9 && context.hour < 17 };"#
                    .into(),
            },
        ];
        let s = crate::compile(&sources).schema.unwrap();
        let mut ctx = ctx(true);
        ctx.clock = crate::clock::Clock {
            weekday: 2,
            hour: 10,
            minute: 0,
        };
        let plan = check_plan(
            &s,
            "Note",
            &Value::Int(1),
            Action::Read,
            &ctx,
            Dialect::Sqlite,
        )
        .unwrap();
        let bound = |p: crate::clock::Part| {
            plan.binds
                .iter()
                .filter(|b| b.source == Source::Clock)
                .any(|b| b.value == Some(Value::Int(ctx.clock.get(p))))
        };
        assert!(
            bound(crate::clock::Part::Weekday) && bound(crate::clock::Part::Hour),
            "{plan:?}"
        );
        let mut other = ctx.clone();
        other.tenant = Some(Value::Int(99));
        other.clock.hour = 18;
        for d in [Dialect::Sqlite, Dialect::Postgres] {
            for contexts in [[ctx.clone(), other.clone()], [other.clone(), ctx.clone()]] {
                let plan = ids_plan(&s, &["Note"], &READ, &contexts, d)
                    .unwrap()
                    .unwrap();
                let clocks: Vec<_> = plan
                    .binds
                    .iter()
                    .filter(|b| b.source == Source::Clock)
                    .map(|b| b.value.clone())
                    .collect();
                assert_eq!(
                    clocks,
                    contexts
                        .iter()
                        .flat_map(|c| [
                            Some(Value::Int(c.clock.weekday)),
                            Some(Value::Int(c.clock.hour))
                        ])
                        .collect::<Vec<_>>()
                );
            }
        }
        // The tenant's time zone must be one the time zone database knows.
        let zone = |z: &str| {
            [(
                crate::schema::TIME_ZONE.to_string(),
                Some(Value::Text(z.into())),
            )]
            .into_iter()
            .collect::<crate::write::Values>()
        };
        let e = crate::write::update_plan(
            &s,
            "Shop",
            &Value::Int(1),
            &zone("Mars/Base"),
            None,
            &ctx,
            Dialect::Sqlite,
        )
        .unwrap_err();
        assert!(e.contains("must name a time zone"), "{e}");
        assert!(crate::write::update_plan(
            &s,
            "Shop",
            &Value::Int(1),
            &zone("Europe/Belgrade"),
            None,
            &ctx,
            Dialect::Sqlite
        )
        .is_ok_and(|p| p.sql.contains("time_zone")));
        // An app's own `time_zone` on the tenant must be a String.
        let wrong = [crate::Source {
            name: "schema/app.cedarschema".into(),
            text: "@tenant entity Shop { admin: Role, time_zone: Long };".into(),
        }];
        let d = crate::compile(&wrong).diagnostics;
        assert!(d.iter().any(|d| d.code == "P0182"), "{d:?}");
    }

    #[test]
    fn refuses_what_it_cannot_honour() {
        assert!(bind("SELECT :nobody", Dialect::Sqlite, |n| Err(missing(n))).is_err());
    }

    #[test]
    fn a_scoped_token_does_only_what_it_names() {
        let s = schema();
        let open = ctx(true);
        let mut reader = ctx(true);
        reader.scopes = Some(
            [Scope {
                model: "Project".into(),
                action: Target::Action(Action::Read),
            }]
            .into(),
        );
        let list = q(r#"{"model":"Project"}"#);
        let d = Dialect::Sqlite;
        // What the token names, the caller does as without a token.
        assert_eq!(
            list_plan(&s, &list, &reader, d).unwrap().sql,
            list_plan(&s, &list, &open, d).unwrap().sql
        );
        let id = Value::Int(7);
        let read = Target::Action(Action::Read);
        assert_eq!(
            check_target_plan(&s, "Project", &id, &read, &reader, d)
                .unwrap()
                .sql,
            check_target_plan(&s, "Project", &id, &read, &open, d)
                .unwrap()
                .sql
        );
        // What it does not name, nothing passes.
        let del = Target::Action(Action::Delete);
        assert!(check_target_plan(&s, "Project", &id, &del, &reader, d)
            .unwrap()
            .sql
            .contains("((1 = 0) AND ("));
        assert!(
            crate::write::delete_plan(&s, "Project", &id, None, &reader, d)
                .unwrap()
                .sql
                .contains("((1 = 0) AND (")
        );
        let mut writer = ctx(true);
        writer.scopes = Some(
            [Scope {
                model: "Project".into(),
                action: Target::Action(Action::Update),
            }]
            .into(),
        );
        assert!(list_plan(&s, &list, &writer, d)
            .unwrap()
            .sql
            .ends_with("scoped WHERE 1 = 0"));
        assert!(count_plan(&s, &list, &writer, d)
            .unwrap()
            .sql
            .ends_with("scoped WHERE 1 = 0"));
        assert!(ids_plan(&s, &["Project"], &READ, &[writer.clone()], d)
            .unwrap()
            .is_none());
        let guard = &explain_plans(&s, "Project", &id, &read, &writer, d).unwrap()[0];
        assert!(
            guard.plan.sql.contains("1 = 0") && guard.rule.contains("token"),
            "{guard:?}"
        );
        // An app's own action is one no token names.
        let publish = Target::Custom("publish".into());
        assert!(matches!(reader.reach("Project", &publish), Reach::Nothing));
        assert!(!matches!(open.reach("Project", &publish), Reach::Nothing));
    }

    #[test]
    fn only_cross_tenant_grant_lookups_need_lateral() {
        let src = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let s = crate::schema::compile(&[
            src("app.cedarschema", "@tenant entity Shop { name: String, member: Role }; entity User; entity Item in [Shop] { shop: Shop, name: String };"),
            src("app.cedar", r#"@grant("viewer")
                permit (principal in ?principal, action == Action::"read", resource is Item in ?resource);"#),
        ]).schema.unwrap();
        let mut other = ctx(true);
        other.tenant = Some(Value::Int(2));
        let contexts = [ctx(true), other];
        for d in [Dialect::Postgres, Dialect::Sqlite] {
            let one = ids_plan(&s, &["Item"], &READ, &contexts[..1], d)
                .unwrap()
                .unwrap();
            assert!(!one.sql.contains("LATERAL"));
            assert!(one.sql.contains(" w WHERE w.id = "));
            let both = ids_plan(&s, &["Item"], &READ, &contexts, d)
                .unwrap()
                .unwrap();
            assert_eq!(both.sql.contains("LATERAL"), d == Dialect::Postgres);
        }
    }

    /// The ids plan has one SELECT for all tenants where the caller's roles
    /// are the same, none where it may read nothing, and its placeholders
    /// shift past a query's own, outside quoted strings.
    #[test]
    fn ids_plans_filter_other_queries() {
        let s = schema();
        let within = |tenant: i64, role: &str, member: bool| {
            let mut c = ctx(member);
            c.tenant = Some(Value::Int(tenant));
            c.roles = [role.to_string()].into();
            c
        };
        let mut many: Vec<_> = (0..300).map(|t| within(t, "editor", true)).collect();
        many.push(within(300, "admin", true));
        many.push(within(301, "admin", false));
        for d in [Dialect::Postgres, Dialect::Sqlite] {
            let ids = ids_plan(&s, &["Project"], &READ, &many, d)
                .unwrap()
                .unwrap();
            // Editor in 300 tenants and admin in one.
            assert_eq!(ids.sql.matches("w.id IN (").count(), 1, "{}", ids.sql);
            assert!(ids.sql.contains(" w WHERE w.id = "), "{}", ids.sql);
            assert!(!ids.sql.contains("LATERAL"), "{}", ids.sql);
            assert_eq!(ids.sql.matches("UNION ALL").count(), 1, "{}", ids.sql);
            let tenants = ids.binds.iter().filter(|b| b.source == Source::Tenant);
            assert_eq!(tenants.count(), 301, "each member tenant once");
            assert_eq!(ids.columns[0].ty, ColumnType::Id);
            assert!(ids_plan(&s, &["Project"], &READ, &many[301..], d)
                .unwrap()
                .is_none());
        }
        assert_eq!(
            shift(
                "a = $1 AND b IN ($2, $10) AND c = '$1' AND d = $x",
                Dialect::Postgres,
                11
            ),
            "a = $12 AND b IN ($13, $21) AND c = '$1' AND d = $x"
        );
        assert_eq!(
            shift("a = ?1 AND b = 'it''s ?2' AND c = ?2", Dialect::Sqlite, 3),
            "a = ?4 AND b = 'it''s ?2' AND c = ?5"
        );
    }

    fn related() -> Schema {
        let sources = [
            crate::schema::Source {
                name: "schema.cedarschema".into(),
                text: r#"
                    @tenant entity Shop { name: String, member: Role };
                    entity User;
                    entity Folder in [Shop] { shop: Shop, owner: User, name: String, rank: Long };
                    entity Label in [Shop] { shop: Shop, owner: User, name: String };
                    entity NoteTag in [Shop] { shop: Shop, note: Note, name: String };
                    @search("tags.name")
                    entity Note in [Shop] {
                      shop: Shop, owner: User, parent?: Note, folder?: Folder, labels: Set<Label>,
                      @reverse("note") tags: Set<NoteTag>, @search title: String,
                    };
                "#
                .into(),
            },
            crate::schema::Source {
                name: "policies.cedar".into(),
                text: r#"
                    permit (principal, action == Action::"read", resource is Note)
                    when { principal in resource.shop.member };
                    permit (principal, action == Action::"read", resource is Folder)
                    when { principal in resource.shop.member };
                    permit (principal, action == Action::"read", resource is Label)
                    when { principal in resource.shop.member };
                    permit (principal, action == Action::"read", resource is NoteTag)
                    when { principal in resource.shop.member };
                "#
                .into(),
            },
        ];
        let c = crate::schema::compile(&sources);
        c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics))
    }

    #[test]
    fn a_filter_on_a_path_binds_as_the_column_it_reaches() {
        let schema = related();
        let ctx = ctx(true);
        for (filter, ty) in [
            (
                r#"{"field": "folder.name", "op": "eq", "value": "Work"}"#,
                ColumnType::Scalar {
                    scalar: Scalar::Text,
                },
            ),
            (
                r#"{"field": "folder.rank", "op": "gt", "value": 2}"#,
                ColumnType::Scalar {
                    scalar: Scalar::Int,
                },
            ),
            (
                r#"{"field": "labels", "op": "eq", "value": 20}"#,
                ColumnType::Id,
            ),
            (
                r#"{"field": "labels.name", "op": "eq", "value": "red"}"#,
                ColumnType::Scalar {
                    scalar: Scalar::Text,
                },
            ),
            (
                r#"{"field": "tags", "op": "in", "values": [30, 31]}"#,
                ColumnType::Id,
            ),
            (
                r#"{"field": "tags.name", "op": "eq", "value": "urgent"}"#,
                ColumnType::Scalar {
                    scalar: Scalar::Text,
                },
            ),
        ] {
            let q = q(&format!(r#"{{"model": "Note", "filters": [{filter}]}}"#));
            for d in [Dialect::Sqlite, Dialect::Postgres] {
                for plan in [
                    list_plan(&schema, &q, &ctx, d),
                    count_plan(&schema, &q, &ctx, d),
                ] {
                    let plan = plan.unwrap_or_else(|e| panic!("{filter}: {e}"));
                    let tys: Vec<_> = plan
                        .binds
                        .iter()
                        .filter(|b| matches!(&b.source, Source::Query { name } if name.starts_with('f')))
                        .map(|b| b.ty)
                        .collect();
                    assert!(
                        !tys.is_empty() && tys.iter().all(|t| *t == ty),
                        "{filter}: {tys:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_scope_names_an_action_of_the_apps_own() {
        let mut token = ctx(true);
        let publish = Target::Custom("publish".into());
        token.scopes = Some(Default::default());
        assert_eq!(token.reach("Project", &publish), Reach::Nothing);
        token.scoped_records.push(ScopedRecord {
            model: "Project".into(),
            action: publish.clone(),
            id: Value::Int(7),
        });
        let reach = |t: &AccessContext, action: &str| t.reach("Project", &Scope::target(action));
        assert_eq!(
            reach(&token, "publish"),
            Reach::Records(vec![Value::Int(7)])
        );
        let covers = |t: &AccessContext, id| t.covers("Project", &publish, &Value::Int(id));
        assert!(covers(&token, 7) && !covers(&token, 8));
        for other in ["read", "update", "archive"] {
            assert_eq!(reach(&token, other), Reach::Nothing, "{other}");
        }
        let scope: Scope =
            serde_json::from_str(r#"{"model":"Project","action":"publish"}"#).unwrap();
        assert_eq!(scope.action, publish);
        token.scopes = Some([scope].into());
        assert_eq!(reach(&token, "publish"), Reach::All);
        assert!(covers(&token, 8));
        assert_eq!(token.reach("Note", &publish), Reach::Nothing);
    }

    #[test]
    fn a_scoped_token_may_not_filter_or_search_through_what_it_may_not_read() {
        let schema = related();
        let mut ctx = ctx(true);
        ctx.scopes = Some(
            [Scope {
                model: "Note".into(),
                action: Target::Action(Action::Read),
            }]
            .into(),
        );
        let ok =
            q(r#"{"model": "Note", "filters": [{"field": "title", "op": "eq", "value": "Plan"}]}"#);
        list_plan(&schema, &ok, &ctx, Dialect::Sqlite).unwrap();
        for (json, model) in [
            (r#"{"model": "Note", "search": "urgent"}"#, "NoteTag"),
            (
                r#"{"model": "Note", "filters": [{"field": "tags", "op": "not_null"}]}"#,
                "NoteTag",
            ),
            (
                r#"{"model": "Note", "filters": [{"field": "folder.name", "op": "eq", "value": "Work"}]}"#,
                "Folder",
            ),
            (
                r#"{"model": "Note", "filters": [{"field": "labels.name", "op": "eq", "value": "red"}]}"#,
                "Label",
            ),
        ] {
            for plan in [
                list_plan(&schema, &q(json), &ctx, Dialect::Sqlite),
                count_plan(&schema, &q(json), &ctx, Dialect::Sqlite),
            ] {
                let e = plan.map(|_| ()).unwrap_err();
                assert_eq!(
                    e,
                    format!("the token does not allow reading `{model}`"),
                    "{json}"
                );
            }
        }
        let mut limited = ctx.clone();
        limited.scopes = Some(Default::default());
        limited.scoped_records.push(ScopedRecord {
            model: "Note".into(),
            action: Target::Action(Action::Read),
            id: Value::Int(1),
        });
        for json in [
            r#"{"model":"Note","joins":["parent"]}"#,
            r#"{"model":"Note","filters":[{"field":"parent.title","op":"eq","value":"a"}]}"#,
        ] {
            for d in [Dialect::Sqlite, Dialect::Postgres] {
                assert!(list_plan(&schema, &q(json), &limited, d).is_err());
                assert!(count_plan(&schema, &q(json), &limited, d).is_err());
                list_plan(&schema, &q(json), &ctx, d).unwrap();
            }
        }
        // With the related model in scope too, the same query plans.
        ctx.scopes.as_mut().unwrap().insert(Scope {
            model: "NoteTag".into(),
            action: Target::Action(Action::Read),
        });
        list_plan(
            &schema,
            &q(r#"{"model": "Note", "search": "urgent"}"#),
            &ctx,
            Dialect::Sqlite,
        )
        .unwrap();
    }
}

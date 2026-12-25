//! What one caller may do with one record, and why: every action with each
//! step of its rule, and every field. It is asked in one statement, so that
//! all of it is about the same moment.

use serde::{Deserialize, Serialize};

use crate::contract::{self, AccessContext, Step};
use crate::explore::{self, SeenAs};
use crate::list::Value;
use crate::policy::{Action, FieldAction, Target};
use crate::schema::Schema;
use crate::sql::{ident, Dialect};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Ask {
    #[serde(flatten)]
    pub of: SeenAs,
    pub model: String,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Access {
    /// Whether there is such a record.
    pub found: bool,
    pub actions: Vec<Answer>,
    pub fields: Vec<Field>,
}

impl Access {
    /// Whether there is such a record and the caller may read it.
    pub fn readable(&self) -> bool {
        let read = self.actions.iter().find(|a| a.action == "read");
        self.found && read.is_some_and(|a| a.allowed)
    }

    /// The same answer without the steps of the rules, which tell what the
    /// record holds: for one who asks about someone else.
    pub fn without_steps(mut self) -> Self {
        for action in &mut self.actions {
            action.steps.clear();
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Answer {
    pub action: String,
    pub allowed: bool,
    pub steps: Vec<Held>,
}

/// A step of a rule, and whether it holds.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Held {
    /// `guard`, `allow` or `deny`.
    pub kind: String,
    pub rule: String,
    pub holds: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Field {
    pub name: String,
    pub read: bool,
    pub update: bool,
    /// It has a rule of its own, on top of the record's.
    pub ruled: bool,
}

/// The question, ready to be asked of a database.
pub struct Survey {
    pub sql: String,
    asked: Vec<(Target, Vec<Step>)>,
    /// The fields, and whether each has rules of its own.
    fields: Vec<(String, bool)>,
}

/// The answer for a caller who is allowed nothing, or a record it does not
/// see: every action and field of `model`, none allowed.
pub fn nothing(schema: &Schema, model: &str) -> Result<Access, String> {
    let m = schema
        .models
        .get(model)
        .ok_or_else(|| format!("unknown model `{model}`"))?;
    let of_record = [Action::Read, Action::Update, Action::Delete].map(|a| a.as_str().to_string());
    let actions = of_record.into_iter().chain(m.actions.iter().cloned());
    let ruled = |name: &str| m.access.fields.get(name).is_some_and(|r| !r.is_empty());
    Ok(Access {
        found: false,
        actions: actions
            .map(|action| Answer {
                action,
                allowed: false,
                steps: Vec::new(),
            })
            .collect(),
        fields: m
            .fields
            .values()
            .map(|f| Field {
                name: f.name.clone(),
                read: false,
                update: false,
                ruled: ruled(&f.name),
            })
            .collect(),
    })
}

/// Everything about record `id` of `model`, for a caller whose context is
/// `ctx`. Creating is not among it: that is asked of a record to come.
pub fn survey(
    schema: &Schema,
    model: &str,
    id: &str,
    ctx: &AccessContext,
    d: Dialect,
) -> Result<Survey, String> {
    let m = schema
        .models
        .get(model)
        .ok_or_else(|| format!("unknown model `{model}`"))?;
    let of_record = [Action::Read, Action::Update, Action::Delete].map(Target::Action);
    let mut targets: Vec<Target> = of_record.into();
    targets.extend(m.actions.iter().cloned().map(Target::Custom));
    let mut fields = Vec::new();
    for f in m.fields.values() {
        let rules = m.access.fields.get(&f.name).filter(|r| !r.is_empty());
        if let Some(rules) = rules {
            let own = rules.keys().map(|a| Target::Field(f.name.clone(), *a));
            targets.extend(own);
        }
        fields.push((f.name.clone(), rules.is_some()));
    }
    let own = explore::id_literal(id, d).ok_or_else(|| format!("`{id}` is not an id"))?;
    let id = Value::Text(id.into());
    let asked = targets
        .into_iter()
        .map(|t| {
            let steps = contract::explain_plans(schema, model, &id, &t, ctx, d)?;
            Ok((t, steps))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut each = Vec::new();
    for step in asked.iter().flat_map(|(_, steps)| steps) {
        let values = step.plan.binds.iter().map(|b| explore::bound(b, d));
        let values = values.collect::<Result<Vec<_>, _>>()?;
        each.push(contract::placeholders(&step.plan.sql, d, |n| {
            values[n - 1].clone()
        }));
    }
    each.push(format!(
        "SELECT 1 FROM {} WHERE id = {own}",
        ident(&m.table)
    ));
    let each: Vec<String> = each
        .iter()
        .enumerate()
        .map(|(i, sql)| format!("CASE WHEN EXISTS ({sql}) THEN 1 ELSE 0 END AS a{i}"))
        .collect();
    Ok(Survey {
        sql: format!("SELECT {}", each.join(",\n  ")),
        asked,
        fields,
    })
}

impl Survey {
    /// How many columns the statement's one row has, each 1 or 0.
    pub fn columns(&self) -> usize {
        self.asked
            .iter()
            .map(|(_, steps)| steps.len())
            .sum::<usize>()
            + 1
    }

    /// The answer, from whether each column of that row is 1.
    pub fn answer(self, held: Vec<bool>) -> Access {
        let mut held = held.into_iter();
        let mut actions = Vec::new();
        let mut own = Vec::new();
        for (target, steps) in self.asked {
            let steps: Vec<(Step, bool)> = steps.into_iter().zip(held.by_ref()).collect();
            let allowed = contract::verdict(steps.iter().map(|(s, h)| (s, *h)));
            let action = match target {
                Target::Action(a) => a.as_str().to_string(),
                Target::Custom(a) => a,
                Target::Field(name, action) => {
                    own.push((name, action, allowed));
                    continue;
                }
            };
            let steps = steps.into_iter().map(|(s, holds)| Held {
                kind: s.kind,
                rule: s.rule,
                holds,
            });
            actions.push(Answer {
                action,
                allowed,
                steps: steps.collect(),
            });
        }
        let found = held.next() == Some(true);
        let may = |name: &str, of: FieldAction| {
            let own = own.iter().find(|(n, a, _)| n == name && *a == of);
            own.map_or_else(
                || {
                    let action = of.as_action();
                    let of = actions.iter().find(|a| a.action == action.as_str());
                    of.is_some_and(|a| a.allowed)
                },
                |(_, _, allowed)| *allowed,
            )
        };
        let fields = self.fields.into_iter().map(|(name, ruled)| Field {
            read: may(&name, FieldAction::Read),
            update: may(&name, FieldAction::Update),
            name,
            ruled,
        });
        let fields = fields.collect();
        Access {
            found,
            actions,
            fields,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::Caller;

    /// One who asks cannot tell a record that someone may not read from one
    /// that is not there, nor from someone who is not there: each answer has
    /// the same actions and fields.
    #[test]
    fn nothing_is_shaped_as_an_answer() {
        let source = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let c = crate::schema::compile_for(
            &[
                source(
                    "schema/app.cedarschema",
                    r#"@tenant entity Shop { name: String, admin: Role };
                       entity Order { shop: Shop, title: String, total: Long };
                       action "publish" appliesTo { principal: [Human], resource: [Order] };"#,
                ),
                source(
                    "schema/app.cedar",
                    r#"permit (principal, action in [Action::"read", Action::"publish", Action::"update.total"], resource is Order)
                       when { principal in resource.shop.admin };"#,
                ),
            ],
            crate::Runtime::Atom,
        );
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let id = "0b1c6a3e-5f0e-4d8e-9f39-6f1a1b2c3d4e";
        let ctx = AccessContext {
            caller: Caller {
                kind: "human".into(),
                id: Value::Text(id.into()),
            },
            tenant: Some(Value::Text(id.into())),
            member: false,
            roles: Default::default(),
            scopes: None,
            scoped_records: Vec::new(),
            now: 0,
            clock: crate::clock::Clock::at(0, None),
            platform_roles: Default::default(),
            context: Default::default(),
        };
        for d in [Dialect::Postgres, Dialect::Sqlite] {
            let asked = survey(&schema, "Order", id, &ctx, d).expect("plans");
            let columns = asked.columns();
            let answer = asked.answer(vec![false; columns]);
            assert!(answer.actions.iter().any(|a| a.action == "publish"));
            assert!(answer.fields.iter().any(|f| f.ruled));
            assert_eq!(
                answer.without_steps(),
                nothing(&schema, "Order").expect("a model")
            );
        }
        assert!(nothing(&schema, "Odrer").is_err());
    }
}

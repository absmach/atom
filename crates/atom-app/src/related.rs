//! The related records of a list, and the members of its sets: a statement for
//! each time they are asked for, however many records there are, in the
//! transaction of the list.

use crate::{Allowed, Asked, ListError};
use atom_core::db::DbTransaction;
use proton_core::contract::{Plan, RelatedPlan};
use proton_core::list::PARENT;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;

type Rows = Vec<Map<String, Value>>;

/// Gives each of `rows` its records of each of `plans`, as a list under the
/// plan's name: empty where there are none the caller may read. The members of
/// a set come by id, and as null where the caller may not read the set.
pub(crate) fn bring<'a>(
    tx: &'a mut DbTransaction<'_>,
    plans: Vec<RelatedPlan>,
    rows: &'a mut Rows,
) -> Pin<Box<dyn Future<Output = Result<(), ListError>> + Send + 'a>> {
    Box::pin(async move {
        for of in plans {
            let mut seen = HashSet::new();
            let owners: Vec<Value> = (rows.iter())
                .filter_map(|r| r.get(&of.owners).filter(|id| !id.is_null()))
                .filter(|id| seen.insert(id.to_string()))
                .cloned()
                .collect();
            let mut found = match owners.is_empty() {
                true => Rows::new(),
                false => crate::run(tx, &of.plan.of(&owners), "related_sql").await?,
            };
            bring(tx, of.related, &mut found).await?;
            let mut its: HashMap<String, Vec<Value>> = HashMap::new();
            for mut r in found {
                let owner = r.remove(PARENT).unwrap_or_default().to_string();
                let its = its.entry(owner).or_default();
                match of.ids {
                    // An empty set is a row without a member.
                    true => its.extend(r.remove("id").filter(|id| !id.is_null())),
                    false => its.push(Value::Object(r)),
                }
            }
            for r in rows.iter_mut() {
                // Two records may have the same owner, through a reference.
                let own = r.get(&of.owners).and_then(|id| its.get(&id.to_string()));
                let own = match (own, of.ids) {
                    (None, true) => Value::Null,
                    (own, _) => own.cloned().unwrap_or_default().into(),
                };
                r.insert(of.name.clone(), own);
            }
        }
        Ok(())
    })
}

/// Says which of `actions` the caller may do with records of `model`: yes or no
/// to each, in that order.
pub(crate) struct AllowedPlan<'a> {
    pub model: &'a str,
    pub actions: Vec<&'a str>,
    pub plan: Plan,
}

/// What `plans` say of the records in `items` that were `asked` about.
pub(crate) async fn allowed(
    tx: &mut DbTransaction<'_>,
    plans: Vec<AllowedPlan<'_>>,
    asked: &[Asked],
    items: &Rows,
) -> Result<Allowed, ListError> {
    let mut out = Allowed::new();
    for of in plans {
        // Many records may lead to the same one.
        let mut ids = BTreeSet::new();
        for asked in asked.iter().filter(|a| a.model == of.model) {
            for row in items {
                find(row, &asked.under, &asked.id, &mut ids);
            }
        }
        if of.actions.is_empty() {
            // A screen without buttons asks so: there is nothing to look up.
            let none = ids.into_iter().map(|id| (id.into(), Value::Array(vec![])));
            out.insert(of.model.to_string(), none.collect());
            continue;
        }
        let ids: Vec<Value> = ids.into_iter().map(Value::from).collect();
        let rows = match ids.is_empty() {
            true => Rows::new(),
            false => crate::run(tx, &of.plan.of(&ids), "allowed_sql").await?,
        };
        let each = rows.into_iter().filter_map(|row| {
            let id = row.get("id")?.as_str()?.to_string();
            let yes = |i: &usize| row.get(&format!("a{i}")) == Some(&Value::Bool(true));
            let may = (0..of.actions.len()).filter(yes).map(|i| of.actions[i]);
            Some((id, may.collect()))
        });
        out.insert(of.model.to_string(), each.collect());
    }
    Ok(out)
}

/// The ids that `row`, or each row in the lists `under` it, has as `id`.
fn find<'a>(row: &'a Map<String, Value>, under: &[String], id: &str, ids: &mut BTreeSet<&'a str>) {
    match under.split_first() {
        None => ids.extend(row.get(id).and_then(Value::as_str)),
        Some((list, under)) => {
            let rows = row
                .get(list)
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            for row in rows.filter_map(Value::as_object) {
                find(row, under, id, ids);
            }
        }
    }
}

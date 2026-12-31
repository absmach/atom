//! The related records of a list, and the members of its sets: a statement for
//! each time they are asked for, however many records there are, in the
//! transaction of the list.

use crate::ListError;
use atom_core::db::DbTransaction;
use proton_core::contract::{Plan, RelatedPlan};
use proton_core::list::PARENT;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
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

/// Which of `actions` the caller may do with each of `items`, by its id: `plan`
/// says yes or no to each, in that order.
pub(crate) async fn allowed(
    tx: &mut DbTransaction<'_>,
    plan: Plan,
    actions: &[String],
    items: &[Map<String, Value>],
) -> Result<Map<String, Value>, ListError> {
    let ids: Vec<Value> = items.iter().filter_map(|r| r.get("id").cloned()).collect();
    if ids.is_empty() {
        return Ok(Map::new());
    }
    let rows = crate::run(tx, &plan.of(&ids), "allowed_sql").await?;
    let each = rows.into_iter().filter_map(|row| {
        let id = row.get("id")?.as_str()?.to_string();
        let yes = |i: &usize| row.get(&format!("a{i}")) == Some(&Value::Bool(true));
        let may = (0..actions.len()).filter(yes).map(|i| actions[i].clone());
        Some((id, may.collect()))
    });
    Ok(each.collect())
}

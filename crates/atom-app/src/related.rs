//! The related records of a list: a statement for each time they are asked
//! for, however many records there are, in the transaction of the list.

use crate::ListError;
use atom_core::db::DbTransaction;
use proton_core::contract::RelatedPlan;
use proton_core::list::PARENT;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;

type Rows = Vec<Map<String, Value>>;

/// Gives each of `rows` its records of each of `plans`, as a list under the
/// plan's name: empty where there are none the caller may read.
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
                its.entry(owner).or_default().push(Value::Object(r));
            }
            for r in rows.iter_mut() {
                // Two records may have the same owner, through a reference.
                let own = r.get(&of.owners).and_then(|id| its.get(&id.to_string()));
                let own = own.cloned().unwrap_or_default();
                r.insert(of.name.clone(), own.into());
            }
        }
        Ok(())
    })
}

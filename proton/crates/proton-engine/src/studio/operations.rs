//! An app's operations as a person reads them: what each takes, who may call
//! it, and what the rules let nobody do but its code.

use proton_core::condition;
use proton_core::operations::Operation;
use proton_core::screens::{Rules, Said};
use proton_core::verify::Matrix;

#[derive(Debug, serde::Serialize)]
pub struct Shown<'a> {
    #[serde(flatten)]
    pub operation: &'a Operation,
    /// The people who may call it, each with the condition.
    pub who: Vec<(String, Option<String>)>,
    /// What a rule allows while it runs, as `Item` and `update .stock`.
    pub opens: Vec<(&'a str, &'a str)>,
}

/// The `operations` of the app whose access is `matrix`, in words of `rules`.
pub fn shown<'a>(operations: &'a [Operation], matrix: &'a Matrix, rules: &Rules) -> Vec<Shown<'a>> {
    let said = rules.said();
    let show = |of: &'a Operation| {
        let during = format!("{}{}", condition::DURING, of.name);
        let mut opens = Vec::new();
        for c in &matrix.cells {
            let ways = condition::ways(c.condition.as_deref().unwrap_or(""));
            let cell = (c.model.as_str(), c.target.as_str());
            if ways.iter().flatten().any(|x| *x == during) && !opens.contains(&cell) {
                opens.push(cell);
            }
        }
        Shown {
            operation: of,
            who: callers(&said, of),
            opens,
        }
    };
    operations.iter().map(show).collect()
}

fn callers(said: &[Said], of: &Operation) -> Vec<(String, Option<String>)> {
    let action = of.action.replace('_', " ");
    let model = said.iter().filter(|s| s.model == of.model);
    let who = model.flat_map(|s| &s.who);
    who.flat_map(|(role, may)| {
        let may = may.iter().filter(|m| m.actions.contains(&action));
        may.map(|m| (role.clone(), m.when.clone()))
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn an_operation_says_who_calls_it_and_what_it_opens() {
        let shop = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples/shop");
        let p = crate::operations::load(&shop).unwrap();
        let schema = p.schema.as_ref().unwrap();
        let matrix = crate::checks::matrix(schema);
        let all = shown(&p.operations, &matrix, &Rules::new(schema, &matrix));
        let of = &all[0];
        assert_eq!(of.operation.name, "Item.reserve");
        assert!(!of.who.is_empty(), "{of:?}");
        assert!(of.opens.contains(&("Reservation", "create")), "{of:?}");
        // Reading an item is no matter of the operation.
        assert!(!of.opens.contains(&("Item", "read")), "{of:?}");
    }
}

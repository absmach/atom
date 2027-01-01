//! An app's operations as a person reads them: what each takes, who may call
//! it, and what the rules let nobody do but its code.

use proton_core::condition;
use proton_core::jobs::Job;
use proton_core::operations::Operation;
use proton_core::screens::{either, Rules, Said};
use proton_core::verify::{Cell, CellKind, Matrix};
use proton_core::Schema;
use std::collections::BTreeMap;

#[derive(Debug, serde::Serialize)]
pub struct Shown<'a> {
    #[serde(flatten)]
    pub operation: &'a Operation,
    /// The tables of the records it answers with, by their models.
    pub tables: BTreeMap<&'a str, &'a str>,
    /// The people who may call it, each with the condition.
    pub who: Vec<(String, Option<String>)>,
    pub opens: Vec<Opened<'a>>,
    /// The jobs that run it.
    pub jobs: Vec<Runs<'a>>,
}

/// A job, by the operation it runs, or among those of a server.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Runs<'a> {
    pub name: &'a str,
    /// The model of the records it is on.
    pub on: &'a str,
    /// The platform role of the service it runs as, or of who may take it.
    pub role: &'a str,
    /// `15m after Reservation.create`
    pub when: String,
}

/// What a rule allows while an operation runs, beyond what the caller may do
/// without it.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Opened<'a> {
    pub model: &'a str,
    /// `create`, or for one field `update .stock`.
    pub target: &'a str,
    pub roles: Vec<&'a str>,
    pub when: Option<String>,
    /// The fields it leaves out: they have rules of their own.
    pub except: Vec<&'a str>,
}

/// The `operations` of the app whose access is `matrix`, in words of `rules`,
/// with the `jobs` that run them.
pub fn shown<'a>(
    operations: &'a [Operation],
    jobs: &'a [Job],
    schema: &'a Schema,
    matrix: &'a Matrix,
    rules: &Rules,
) -> Vec<Shown<'a>> {
    let said = rules.said();
    let show = |of: &'a Operation| Shown {
        operation: of,
        tables: (of.result.models().into_iter())
            .filter_map(|model| Some((model, schema.models.get(model)?.table.as_str())))
            .collect(),
        who: callers(&said, of),
        opens: opened(matrix, &of.name),
        jobs: runs(jobs, Some(&of.name)),
    };
    operations.iter().map(show).collect()
}

/// Those of `jobs` that run `operation`. Without one, those that a server of
/// the app's own takes.
pub fn runs<'a>(jobs: &'a [Job], operation: Option<&str>) -> Vec<Runs<'a>> {
    let all = jobs.iter().filter(|job| job.run.as_deref() == operation);
    all.map(|job| Runs {
        name: &job.name,
        on: &job.on,
        role: &job.role,
        when: job.when(),
    })
    .collect()
}

fn opened<'a>(matrix: &'a Matrix, operation: &str) -> Vec<Opened<'a>> {
    let during = format!("{}{operation}", condition::DURING);
    // The ways that need the operation, without saying so.
    let ways = |c: &Cell| -> Vec<Vec<String>> {
        let ways = condition::ways(c.condition.as_deref().unwrap_or(""));
        let inside = ways.into_iter().filter(|way| way.contains(&during));
        inside
            .map(|way| way.into_iter().filter(|x| *x != during).collect())
            .collect()
    };
    let mut out: Vec<Opened> = Vec::new();
    for c in &matrix.cells {
        let ways = ways(c);
        if ways.is_empty() {
            continue;
        }
        let when = (!ways.iter().any(Vec::is_empty)).then(|| either(&ways));
        let closed =
            |f: &&'a Cell| f.model == c.model && f.role == c.role && f.kind == CellKind::Never;
        let field = |f: &'a Cell| f.target.strip_prefix(&c.target)?.strip_prefix(" .");
        let except = matrix
            .cells
            .iter()
            .filter(closed)
            .filter_map(field)
            .collect();
        let same = |o: &&mut Opened| {
            o.model == c.model && o.target == c.target && o.when == when && o.except == except
        };
        match out.iter_mut().find(same) {
            Some(o) => o.roles.push(&c.role),
            None => out.push(Opened {
                model: &c.model,
                target: &c.target,
                roles: vec![&c.role],
                when,
                except,
            }),
        }
    }
    out
}

fn callers(said: &[Said], of: &Operation) -> Vec<(String, Option<String>)> {
    let action = of.action.replace('_', " ");
    let model = said.iter().filter(|s| s.model == of.model);
    let who = model.flat_map(|s| &s.who);
    who.flat_map(|(role, may)| {
        let may = may.iter().filter(|m| m.actions.contains(&action));
        may.map(move |m| {
            let role = match m.except.is_empty() {
                true => role.clone(),
                false => format!("{role} except {}", m.except.join(", ")),
            };
            (role, m.when.clone())
        })
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proton_core::screens::May;
    use std::path::Path;

    #[test]
    fn an_operation_says_who_calls_it_and_what_it_opens() {
        let shop = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples/shop");
        let p = crate::operations::load(&shop).unwrap();
        let schema = p.schema.as_ref().unwrap();
        let matrix = crate::checks::matrix(schema);
        let all = shown(
            &p.operations,
            &p.jobs,
            schema,
            &matrix,
            &Rules::new(schema, &matrix),
        );
        let of = &all[0];
        assert_eq!(of.operation.name, "Item.reserve");
        assert!(!of.who.is_empty(), "{of:?}");
        let opens = |model: &str| of.opens.iter().find(|o| o.model == model).unwrap();
        assert_eq!(of.opens.len(), 2, "{of:?}");
        // An admin updates items without it.
        let item = opens("Item");
        assert_eq!((item.target, &item.roles[..]), ("update", &["member"][..]));
        assert_eq!(
            (&item.when, &item.except[..]),
            (&None, &["name", "price"][..])
        );
        let made = opens("Reservation");
        assert_eq!((made.target, made.roles.len()), ("create", 2));
        assert!(made.when.as_ref().unwrap().contains("owner"), "{made:?}");

        let may = May {
            when: None,
            actions: vec!["reserve".into()],
            except: vec!["guest".into()],
        };
        let said = Said {
            model: "Item".into(),
            who: vec![("Everyone".into(), vec![may])],
        };
        let who = callers(&[said], of.operation);
        assert_eq!(who, [("Everyone except guest".to_string(), None)]);
    }
}

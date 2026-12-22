//! Why a caller may do something or not: every answer for the callers and
//! records of the test fixtures, by the evaluator and by Cedar.

use crate::studio::project::Open;
use proton_core::cedar::{CedarDecision, Engine};
use proton_core::eval::{principal_model, Decision, Ent, Evaluator, Request, Val, World};
use proton_core::policy::{Action, Target};
use proton_core::schema::{Schema, Scope};

/// One record's row: its decisions per action, the evaluator's and Cedar's.
#[derive(serde::Serialize)]
pub struct Row {
    pub id: i64,
    pub label: String,
    pub cells: Vec<(Action, bool, bool)>,
}

/// A short name for a record: its name, title or email when it has one.
fn label_of(rec: &std::collections::BTreeMap<String, Val>) -> String {
    ["name", "title", "email", "serial", "sku"]
        .iter()
        .find_map(|k| match rec.get(*k) {
            Some(Val::Str(s)) => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

pub(crate) fn in_tenant(
    schema: &Schema,
    model: &str,
    id: i64,
    rec: &std::collections::BTreeMap<String, Val>,
    tenant: Option<i64>,
) -> bool {
    let Some(m) = schema.models.get(model) else {
        return false;
    };
    match (&m.scope, tenant) {
        (Scope::Global, _) => true,
        (Scope::TenantRoot, Some(t)) => id == t,
        // Fixtures write references as ids or as records.
        (Scope::Tenant { field }, Some(t)) => match rec.get(field) {
            Some(Val::Ent(e)) => e.id == t,
            Some(Val::Int(i)) => *i == t,
            _ => false,
        },
        _ => false,
    }
}

/// The people and other callers there are: each as a case names it, and in
/// words.
pub fn callers(schema: &Schema, world: &World) -> Vec<(String, String)> {
    schema
        .principal_kinds()
        .into_iter()
        .flat_map(|k| {
            let model = principal_model(schema, &k);
            let kind = k.as_str().to_string();
            world
                .records
                .get(&model)
                .into_iter()
                .flatten()
                .map(move |(id, rec)| {
                    (
                        format!("{kind}:{id}"),
                        format!("{kind}:{id} {}", label_of(rec)),
                    )
                })
        })
        .collect()
}

/// The tenants to call in, the last being none.
pub fn tenants(schema: &Schema, world: &World) -> Vec<(Option<i64>, String)> {
    let named = schema.tenant.iter().flat_map(|t| {
        let all = world.records.get(t).into_iter().flatten();
        all.map(move |(id, rec)| (Some(*id), format!("{t}#{id} {}", label_of(rec))))
    });
    named.chain([(None, "no tenant".to_string())]).collect()
}

/// What `req` may do with every record in reach, by model.
pub fn answers(
    schema: &Schema,
    world: &World,
    req: &Request,
    tenant: Option<i64>,
) -> Vec<(String, Vec<Row>)> {
    let mut grid = Vec::new();
    let engine = Engine::new(schema).ok();
    let ev = Evaluator::new(schema, world, req);
    for (model, recs) in &world.records {
        let rows: Vec<Row> = recs
            .iter()
            .filter(|(id, rec)| in_tenant(schema, model, **id, rec, tenant))
            .map(|(id, rec)| Row {
                id: *id,
                label: label_of(rec),
                cells: Action::ALL
                    .iter()
                    .map(|&a| {
                        let ent = Ent {
                            model: model.clone(),
                            id: *id,
                        };
                        let cedar = engine.as_ref().is_some_and(|e| {
                            e.decide(schema, world, req, &ent, &Target::Action(a))
                                .allowed
                        });
                        (a, ev.decide(model, a, *id).allowed, cedar)
                    })
                    .collect(),
            })
            .collect();
        if !rows.is_empty() {
            grid.push((model.clone(), rows));
        }
    }
    grid
}

/// One decision with its reasons, and Cedar's.
pub fn decide(
    schema: &Schema,
    world: &World,
    req: &Request,
    model: &str,
    id: i64,
    target: &Target,
) -> (Decision, Option<CedarDecision>) {
    let d = Evaluator::new(schema, world, req).decide_target(model, target, id);
    let model = model.to_string();
    let engine = Engine::new(schema).ok();
    let cedar = engine.map(|e| e.decide(schema, world, req, &Ent { model, id }, target));
    (d, cedar)
}

/// A decision as a case of `access.tests.toml`.
pub fn case(
    caller: &str,
    tenant: Option<i64>,
    model: &str,
    id: i64,
    target: &Target,
    allowed: bool,
) -> String {
    let (action, field) = match target {
        Target::Action(a) => (a.as_str(), None),
        Target::Field(f, fa) => (fa.as_action().as_str(), Some(f.clone())),
        Target::Custom(n) => (n.as_str(), None),
    };
    let mut case = format!("\n[[case]]\ncaller = \"{caller}\"\n");
    if let Some(t) = tenant {
        case += &format!("tenant = {t}\n");
    }
    case += &format!(
        "model = \"{}\"\nid = {}\naction = \"{action}\"\n",
        model, id
    );
    if let Some(f) = field {
        case += &format!("field = \"{f}\"\n");
    }
    case += &format!("expect = {allowed}\nwhy = \"saved from Studio\"\n");
    case
}

/// Add a case to the project's.
pub fn save_case(ws: &Open, case: &str) -> std::io::Result<()> {
    let file = "access.tests.toml";
    let text = std::fs::read_to_string(ws.dir.join(file)).unwrap_or_default();
    ws.save(file, &format!("{}\n{case}", text.trim_end()))
}

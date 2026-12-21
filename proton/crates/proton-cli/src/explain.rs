//! One decision against the test fixtures, decided by the evaluator (with its
//! trace) and by Cedar. Shared by `proton explain`, Studio and the MCP server.

use anyhow::{bail, ensure, Context, Result};
use proton_core::cases::{self, Suite};
use proton_core::cedar::{CedarDecision, Engine};
use proton_core::eval::{Decision, Ent, Evaluator, Request};
use proton_core::policy::{Action, FieldAction, Target};
use proton_core::Schema;
use serde::{Deserialize, Serialize};

/// The request to explain.
#[derive(Deserialize)]
pub struct Ask {
    /// `user:10` or `device:3`.
    pub caller: String,
    pub tenant: Option<i64>,
    pub model: String,
    pub id: i64,
    #[serde(default = "read")]
    pub action: String,
    pub field: Option<String>,
}

fn read() -> String {
    "read".into()
}

#[derive(Serialize)]
pub struct Explained {
    pub request: Request,
    pub decision: Decision,
    pub cedar: CedarDecision,
}

/// What `action` on `model`, or on one `field` of it, asks for.
pub fn target(schema: &Schema, model: &str, action: &str, field: Option<String>) -> Result<Target> {
    let m = schema
        .models
        .get(model)
        .with_context(|| format!("unknown model `{model}`"))?;
    let of = Action::parse(action);
    if let Some(f) = field.filter(|f| !f.is_empty()) {
        ensure!(m.fields.contains_key(&f), "`{model}` has no field `{f}`");
        return Ok(match of {
            Some(Action::Read) => Target::Field(f, FieldAction::Read),
            Some(Action::Update) => Target::Field(f, FieldAction::Update),
            _ => bail!("a field is read or updated"),
        });
    }
    if let Some(a) = of {
        return Ok(Target::Action(a));
    }
    ensure!(
        m.actions.iter().any(|a| a == action),
        "action is read, create, update or delete, or one of the model's own"
    );
    Ok(Target::Custom(action.into()))
}

pub fn explain(schema: &Schema, suite: &Suite, ask: Ask) -> Result<Explained> {
    let request = cases::request(schema, &suite.world, &ask.caller, ask.tenant, suite.now)
        .context("caller must look like user:10 or device:3")?;
    let target = target(schema, &ask.model, &ask.action, ask.field)?;
    let ev = Evaluator::new(schema, &suite.world, &request);
    let decision = ev.decide_target(&ask.model, &target, ask.id);
    let engine = Engine::new(schema).map_err(anyhow::Error::msg)?;
    let ent = Ent {
        model: ask.model,
        id: ask.id,
    };
    let cedar = engine.decide(schema, &suite.world, &request, &ent, &target);
    Ok(Explained {
        request,
        decision,
        cedar,
    })
}

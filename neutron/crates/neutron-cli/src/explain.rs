//! One decision against the test fixtures, decided by the evaluator (with its
//! trace) and by Cedar. Shared by `neutron explain`, Studio and the MCP server.

use anyhow::{ensure, Context, Result};
use neutron_core::cases::{self, Suite};
use neutron_core::cedar::{CedarDecision, Engine};
use neutron_core::eval::{Decision, Ent, Evaluator, Request};
use neutron_core::policy::{Action, FieldAction, Target};
use neutron_core::Schema;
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

pub fn explain(schema: &Schema, suite: &Suite, ask: Ask) -> Result<Explained> {
    let request = cases::request(schema, &suite.world, &ask.caller, ask.tenant, suite.now)
        .context("caller must look like user:10 or device:3")?;
    let a = Action::parse(&ask.action).context("action is read, create, update or delete")?;
    ensure!(
        schema.models.contains_key(&ask.model),
        "unknown model `{}`",
        ask.model
    );
    let target = match ask.field.filter(|f| !f.is_empty()) {
        Some(f) => {
            let fa = if a == Action::Read {
                FieldAction::Read
            } else {
                FieldAction::Update
            };
            Target::Field(f, fa)
        }
        None => Target::Action(a),
    };
    let ev = Evaluator::new(schema, &suite.world, &request);
    let decision = match &target {
        Target::Field(f, fa) => ev.decide_field(&ask.model, f, *fa, ask.id),
        Target::Action(a) => ev.decide(&ask.model, *a, ask.id),
    };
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

//! Cedar decides requests at runtime; the policy IR is what the proofs and the
//! SQL are about. Both must decide every request in the example fixtures the
//! same way.

use neutron_core::cases;
use neutron_core::cedar::Engine;
use neutron_core::eval::{Ent, Evaluator};
use neutron_core::policy::{Action, FieldAction, Target};
use neutron_core::project;
use std::path::Path;

#[test]
fn cedar_and_the_policy_ir_agree_on_the_examples() {
    let mut checked = 0;
    for name in ["projects", "projects-fixed", "grants"] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(name);
        let p = project::load(&dir).expect("example loads");
        let schema = p.schema.as_ref().expect("example compiles");
        let suite = p.suite.as_ref().expect("example has tests");
        let engine = Engine::new(schema).expect("Cedar loads");
        let callers: Vec<String> = suite.world.records["User"]
            .keys()
            .map(|id| format!("user:{id}"))
            .collect();
        let tenants: Vec<i64> = suite.world.records[schema.tenant.as_deref().unwrap()]
            .keys()
            .copied()
            .collect();
        for caller in &callers {
            for &tenant in &tenants {
                let req =
                    cases::request(schema, &suite.world, caller, Some(tenant), suite.now).unwrap();
                let ev = Evaluator::new(schema, &suite.world, &req);
                for (model, recs) in &suite.world.records {
                    let m = &schema.models[model];
                    let mut targets: Vec<Target> =
                        Action::ALL.into_iter().map(Target::Action).collect();
                    for f in m.fields.keys() {
                        targets.push(Target::Field(f.clone(), FieldAction::Read));
                        targets.push(Target::Field(f.clone(), FieldAction::Update));
                    }
                    for &id in recs.keys() {
                        let ent = Ent {
                            model: model.clone(),
                            id,
                        };
                        for t in &targets {
                            let ir = match t {
                                Target::Action(a) => ev.decide(model, *a, id),
                                Target::Field(f, fa) => ev.decide_field(model, f, *fa, id),
                            };
                            let c = engine.decide(schema, &suite.world, &req, &ent, t);
                            assert!(
                                c.errors.is_empty(),
                                "{name}: {caller} {t} {model}#{id}: {:?}",
                                c.errors
                            );
                            assert_eq!(
                                c.allowed,
                                ir.allowed,
                                "{name}: {caller} in {tenant} {t} {model}#{id}: cedar {:?}\n{}",
                                c.reasons,
                                ir.trace.render()
                            );
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(checked > 500, "only {checked} requests checked");
}

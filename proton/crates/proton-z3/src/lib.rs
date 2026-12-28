//! Z3 as a Proton solver: the system libz3, or Z3 compiled into the binary
//! with the `bundled` feature.

use proton_core::smt::{SatResult, SmtVal, Solver};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock, PoisonError};

/// Scripts and their answers. Models with the same rules ask the same, on
/// large projects tens of times, and a change to one rule leaves what is asked
/// of the others as it was.
fn answers() -> &'static Mutex<HashMap<String, SatResult>> {
    static ANSWERS: OnceLock<Mutex<HashMap<String, SatResult>>> = OnceLock::new();
    ANSWERS.get_or_init(Mutex::default)
}

/// How many answers are kept, a few MB of them.
const KEPT: usize = 4096;

pub struct Z3 {
    /// Per-query time limit in milliseconds.
    pub timeout_ms: u32,
}

impl Default for Z3 {
    fn default() -> Self {
        Z3 { timeout_ms: 10_000 }
    }
}

impl Solver for Z3 {
    fn name(&self) -> String {
        format!("z3 {}", z3::full_version())
    }

    fn check(&self, script: &str) -> SatResult {
        let kept = || answers().lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = kept().get(script) {
            return known.clone();
        }
        let answer = self.solve(script);
        // More time might tell what is unknown.
        if !matches!(answer, SatResult::Unknown(_)) {
            let mut kept = kept();
            if kept.len() >= KEPT {
                kept.clear();
            }
            kept.insert(script.to_string(), answer.clone());
        }
        answer
    }
}

impl Z3 {
    fn solve(&self, script: &str) -> SatResult {
        let solver = z3::Solver::new();
        let mut params = z3::Params::new();
        params.set_u32("timeout", self.timeout_ms);
        if let Err(e) = solver.set_params(&params) {
            return SatResult::Unknown(format!("cannot set parameters: {e:?}"));
        }
        if let Err(e) = solver.load_smtlib2(script) {
            return SatResult::Unknown(format!("script rejected: {e:?}"));
        }
        match solver.check() {
            z3::SatResult::Unsat => SatResult::Unsat,
            z3::SatResult::Unknown => SatResult::Unknown(
                solver
                    .get_reason_unknown()
                    .unwrap_or_else(|| "unknown".into()),
            ),
            z3::SatResult::Sat => {
                let Some(model) = solver.get_model() else {
                    return SatResult::Unknown("no model".into());
                };
                let mut out = BTreeMap::new();
                for decl in model.iter() {
                    if decl.arity() != 0 {
                        continue;
                    }
                    let Some(z3::Interp::Const(v)) = model.get_interp(&decl) else {
                        continue;
                    };
                    let name = decl.name();
                    let name = name
                        .strip_prefix('|')
                        .and_then(|n| n.strip_suffix('|'))
                        .unwrap_or(&name)
                        .to_string();
                    if let Some(b) = v.as_bool().and_then(|b| b.as_bool()) {
                        out.insert(name, SmtVal::Bool(b));
                    } else if let Some(i) = v.as_int().and_then(|i| i.as_i64()) {
                        out.insert(name, SmtVal::Int(i));
                    }
                }
                SatResult::Sat(out)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solves_and_reads_models() {
        let z = Z3::default();
        match z.check(
            "(declare-const |r.x| Int)\n(declare-const b Bool)\n(assert (and b (= |r.x| 7)))",
        ) {
            SatResult::Sat(m) => {
                assert_eq!(m.get("r.x"), Some(&SmtVal::Int(7)));
                assert_eq!(m.get("b"), Some(&SmtVal::Bool(true)));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(z.check("(assert false)"), SatResult::Unsat));
    }
}

//! What the seeds leave untried of the access rules: a role nobody holds in a
//! tenant, too few records to page through, and decisions that depend on the
//! record for which the seeds hold no example one way or the other.

use crate::studio::why::in_tenant;
use crate::{checks, explain, seeds};
use proton_core::cases::{self, Suite};
use proton_core::eval::{Evaluator, Request, Val, World};
use proton_core::schema::{Origin, Schema};
use proton_core::verify::{CellKind, Matrix, NO_ROLE};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Fewer people than this show little of the lists of people.
const PEOPLE: usize = 24;
/// Fewer records than this of a model never fill a page.
const RECORDS: usize = 100;
/// How many callers holding a role are looked at in each tenant, and how many
/// decisions are made for one role, model and action, before the seeds are
/// said to have no example. Hand-written records, whose ids are the lowest,
/// come first.
const CALLERS: usize = 25;
const TRIES: usize = 2_000;

/// [`gaps`] of the seeds of the project in `dir`; nothing while they are wrong,
/// which [`seeds::check`] says.
pub fn of(dir: &Path, schema: &Schema) -> Vec<String> {
    seeds::read(dir, schema)
        .map(|seeds| gaps(schema, &seeds, &checks::matrix(schema)))
        .unwrap_or_default()
}

/// What to add, in words for whoever writes the seeds. None of it is wrong.
fn gaps(schema: &Schema, seeds: &[(PathBuf, Suite)], matrix: &Matrix) -> Vec<String> {
    let Some((_, first)) = seeds.first() else {
        return vec!["there are no seeds yet".into()];
    };
    let mut world = World::default();
    for (_, suite) in seeds {
        for (model, records) in &suite.world.records {
            let of = world.records.entry(model.clone()).or_default();
            of.extend(records.iter().map(|(id, r)| (*id, r.clone())));
        }
        world.grants.extend(suite.world.grants.iter().cloned());
    }
    world.link_sets(schema);
    let mut out = thin(schema, &world);
    let callers = callers(schema, &world, first.now);
    out.extend(roles(schema, &callers));
    out.extend(untried(schema, &world, &callers, matrix));
    out
}

/// The members of each tenant, by their roles there, joined with `+`; none is
/// the empty name.
type Callers = BTreeMap<i64, BTreeMap<String, Vec<Request>>>;

fn callers(schema: &Schema, world: &World, now: i64) -> Callers {
    let mut out = Callers::new();
    let tenants = schema.tenant.as_ref().and_then(|t| world.records.get(t));
    for id in tenants.into_iter().flat_map(|t| t.keys()) {
        out.entry(*id).or_default();
    }
    let Some(membership) = schema.models.values().find(|m| m.membership) else {
        return out;
    };
    let kinds: BTreeMap<&str, &str> = schema
        .principal_models()
        .filter_map(|m| Some((m.name.as_str(), m.principal.as_ref()?.as_str())))
        .collect();
    for rec in world.records.get(&membership.name).into_iter().flatten() {
        let Some(Val::Ent(who)) = rec.1.get("principal") else {
            continue;
        };
        let Some(kind) = kinds.get(who.model.as_str()) else {
            continue;
        };
        let tenant = out.keys().copied().find(|t| {
            let own = |v: &Val| matches!(v, Val::Int(n) if n == t);
            rec.1.iter().any(|(f, v)| f != "id" && own(v))
        });
        let Some(tenant) = tenant else { continue };
        let mut roles: Vec<&str> = match rec.1.get("roles") {
            Some(Val::Roles(r)) => r.iter().map(String::as_str).collect(),
            _ => Vec::new(),
        };
        roles.sort_unstable();
        let held = out
            .entry(tenant)
            .or_default()
            .entry(roles.join("+"))
            .or_default();
        if held.len() < CALLERS {
            let caller = format!("{kind}:{}", who.id);
            let request = cases::request(schema, world, &caller, Some(tenant), now);
            held.extend(request.filter(|r| r.member));
        }
    }
    out
}

/// Models with few records. Those that link others follow them.
fn thin(schema: &Schema, world: &World) -> Vec<String> {
    let count = |model: &str| world.records.get(model).map_or(0, |r| r.len());
    let mut out = Vec::new();
    let people: usize = schema.principal_models().map(|m| count(&m.name)).sum();
    if people < PEOPLE {
        out.push(format!("{people} callers: make dozens, {PEOPLE} or more"));
    }
    let few: Vec<String> = schema
        .models
        .values()
        .filter(|m| m.origin == Origin::Project && !m.join && !m.external && !m.membership)
        .filter(|m| m.principal.is_none() && Some(&m.name) != schema.tenant.as_ref())
        .map(|m| (count(&m.name), &m.name))
        .filter(|(n, _)| *n < RECORDS)
        .map(|(n, name)| format!("{n} {name}"))
        .collect();
    if !few.is_empty() {
        out.push(format!(
            "few records of {}: make hundreds of what an app has many of, and leave what it has \
             few of",
            few.join(", ")
        ));
    }
    out
}

fn roles(schema: &Schema, callers: &Callers) -> Vec<String> {
    let mut out = Vec::new();
    if callers.len() < 2 && schema.tenant.is_some() {
        out.push("fewer than two tenants: nothing shows that they are kept apart".into());
    }
    for (tenant, held) in callers {
        let mut without: Vec<&str> = (schema.roles.iter().map(String::as_str))
            .filter(|r| !held.contains_key(*r))
            .collect();
        if !held.contains_key("") {
            without.push("no role at all");
        }
        if !without.is_empty() {
            let model = schema.tenant.as_deref().unwrap_or_default();
            out.push(format!(
                "in {model}#{tenant} no member holds just: {}",
                without.join(", ")
            ));
        }
    }
    out
}

/// The decisions that depend on the record, by the proofs, for which the
/// seeds hold no record that is allowed, or none that is denied.
fn untried(schema: &Schema, world: &World, callers: &Callers, matrix: &Matrix) -> Vec<String> {
    // By model and role: the actions with no example allowed, and denied.
    let mut lacks: BTreeMap<(&str, &str), [Vec<&str>; 2]> = BTreeMap::new();
    for cell in &matrix.cells {
        let own = |m: &proton_core::schema::Model| m.origin == Origin::Project;
        if cell.kind != CellKind::Conditional || !schema.models.get(&cell.model).is_some_and(own) {
            continue;
        }
        let (action, field) = match cell.target.split_once(" .") {
            Some((action, field)) => (action, Some(field.to_string())),
            None => (cell.target.as_str(), None),
        };
        let Ok(target) = explain::target(schema, &cell.model, action, field) else {
            continue;
        };
        let role = match cell.role.as_str() {
            NO_ROLE => "",
            role => role,
        };
        let mut seen = [false; 2];
        let mut tries = 0;
        'all: for (tenant, held) in callers {
            let records: Vec<i64> = (world.records.get(&cell.model).into_iter().flatten())
                .filter(|(id, r)| in_tenant(schema, &cell.model, **id, r, Some(*tenant)))
                .map(|(id, _)| *id)
                .collect();
            let requests = held.get(role).into_iter().flatten();
            let asking: Vec<Evaluator> =
                requests.map(|r| Evaluator::new(schema, world, r)).collect();
            // A tenant's share, so that one with many does not take them all.
            let mut share = TRIES / callers.len().max(1);
            for id in records {
                for by in &asking {
                    if share == 0 {
                        continue 'all;
                    }
                    share -= 1;
                    tries += 1;
                    seen[usize::from(!by.decide_target(&cell.model, &target, id).allowed)] = true;
                    if seen == [true; 2] {
                        break 'all;
                    }
                }
            }
        }
        // Nobody to ask as, or nothing to ask about, is said already.
        if tries == 0 {
            continue;
        }
        for (i, seen) in seen.into_iter().enumerate() {
            if !seen {
                lacks.entry((&cell.model, &cell.role)).or_default()[i].push(&cell.target);
            }
        }
    }
    lacks
        .into_iter()
        .map(|((model, role), [allowed, denied])| {
            let say = |what, of: Vec<&str>| {
                (!of.is_empty()).then(|| format!("none they {what} {}", of.join(", ")))
            };
            let parts = [say("may", allowed), say("may not", denied)];
            let parts: Vec<String> = parts.into_iter().flatten().collect();
            format!(
                "of the {model} records looked at as `{role}`: {}",
                parts.join("; ")
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded(name: &str, seed: &str) -> Vec<String> {
        let dir =
            std::env::temp_dir().join(format!("proton_coverage_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["seeds", "schema"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let write = |file: &str, text: &str| std::fs::write(dir.join(file), text).unwrap();
        write("proton.toml", "runtime = \"atom\"\n");
        write(
            "schema/app.cedarschema",
            r#"@tenant entity Shop { @creator admin: Role, clerk: Role };
               entity Note in [Shop] { shop: Shop, owner: Human, title: String };"#,
        );
        write(
            "schema/app.cedar",
            r#"permit (principal, action, resource is Note) when { principal in resource.shop.admin };
               permit (principal is Human, action == Action::"read", resource is Note)
               when { resource.owner == principal && principal in resource.shop.clerk };"#,
        );
        write("seeds/0001_demo.toml", seed);
        let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
        assert_eq!(seeds::problems(&dir, &schema), [""; 0]);
        let gaps = of(&dir, &schema);
        std::fs::remove_dir_all(&dir).unwrap();
        gaps
    }

    #[test]
    fn it_says_what_one_of_everything_leaves_untried() {
        let gaps = seeded(
            "one",
            r#"[fixtures]
            Shop = [{ id = 1, name = "Acme", alias = "acme" }]
            Human = [{ id = 10, name = "ada", tenant = 1 }, { id = 11, name = "ben", tenant = 1 }]
            Membership = [{ id = 1, shop = 1, principal = "human:10", roles = ["admin"] },
                          { id = 2, shop = 1, principal = "human:11", roles = ["clerk"] }]
            Note = [{ id = 1, shop = 1, owner = 11, title = "Ben's" }]"#,
        );
        let all = gaps.join("\n");
        for says in [
            "2 callers",
            "1 Note",
            "fewer than two tenants",
            "in Shop#1 no member holds just: no role at all",
            "of the Note records looked at as `clerk`: none they may not read",
        ] {
            assert!(all.contains(says), "{says}\n{all}");
        }
    }

    #[test]
    fn it_has_nothing_to_say_of_seeds_that_try_every_role_both_ways() {
        let gaps = seeded(
            "all",
            r#"[fixtures]
            Shop = [{ id = 1, name = "Acme", alias = "acme" }, { id = 2, name = "Globex", alias = "globex" }]
            [[generate]]
            model = "Human"
            count = 30
            [[generate]]
            model = "Membership"
            each = "principal"
            count = 1
            [generate.fields]
            roles = [["admin"], ["clerk"], ["clerk"], []]
            [[generate]]
            model = "Note"
            count = 200
            [generate.fields]
            owner = { role = "clerk" }"#,
        );
        assert_eq!(gaps, [""; 0]);
    }
}

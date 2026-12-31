//! The screens suggested from the rules, and the check of changed ones.

use proton_core::project;
use proton_core::schema::{compile_for, Model, Origin, Runtime, Schema, Source};
use proton_core::screens::{
    check, either, fix_all, suggest, Access, Finding, Kind, Level, Rules, Screen, Screens,
};
use proton_core::verify::{Matrix, Verifier};
use proton_z3::Z3;
use std::path::Path;

const MODELS: &str = r#"
@tenant
entity Shop {
  name: String,
  @creator @includes("support") admin: Role,
  support: Role,
  customer: Role,
};
entity OrderStatus enum ["open", "paid"];
entity Item in [Shop] { shop: Shop, name: String, @type("money") price: Long };
entity Order in [Shop] {
  shop: Shop,
  customer: Human,
  @default("open") status: OrderStatus,
  @type("money") total: Long,
  note?: String,
  @type("timestamp") createdAt: Long,
};
entity OrderLine in [Shop] { shop: Shop, order: Order, item: Item, quantity: Long };
"#;

const RULES: &str = r#"
permit (principal, action == Action::"read", resource is Item)
when { principal in resource.shop.support || principal in resource.shop.customer };
permit (principal, action == Action::"update", resource is Item)
when { principal in resource.shop.admin };
permit (principal, action == Action::"read", resource is Order)
when { principal in resource.shop.support || resource.customer == principal };
permit (principal, action == Action::"read.note", resource is Order)
when { principal in resource.shop.support };
permit (principal, action == Action::"create", resource is Order)
when { resource.customer == principal };
permit (principal, action == Action::"update", resource is Order)
when { principal in resource.shop.admin };
permit (principal, action == Action::"read", resource is OrderLine)
when { principal in resource.shop.support || resource.order.customer == principal };
permit (principal is Device, action == Action::"create", resource is Item)
when { principal in resource.shop.admin };
"#;

/// A garage: cars kept by people with no role, shared with others and crews.
const GARAGE_MODELS: &str = r#"
@tenant
entity Garage { name: String, admin: Role };
entity Human in [Crew] { @through("CrewSeat") crews: Set<Crew> };
entity Crew {
  garage: Garage,
  lead: Human,
  name: String,
  @through("CrewSeat") mechanics: Set<Human>,
};
entity CrewSeat { garage: Garage, human: Human, crew: Crew };
entity Car {
  garage: Garage,
  keeper: Human,
  plate: String,
  @type("timestamp") modifiedAt: Long,
};
entity Repair in [Car] { garage: Garage, car: Car, what: String };
action "manage_access" appliesTo { principal: [Human], resource: [Car] };
"#;

const GARAGE_RULES: &str = r#"
permit (principal, action == Action::"read", resource is Human) when { resource has tenant };
permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"update.mechanics"], resource is Crew)
when { resource.lead == principal };
permit (principal, action == Action::"read", resource is CrewSeat)
when { resource.crew.lead == principal };
permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"manage_access"], resource is Car)
when { resource.keeper == principal };
permit (principal, action in [Action::"read", Action::"create", Action::"delete"], resource is Repair)
when { resource.car.keeper == principal };
@grant("borrower")
permit (principal in ?principal, action == Action::"read", resource is Car in ?resource);
@grant("borrower")
permit (principal in ?principal, action in [Action::"read", Action::"create"], resource is Repair in ?resource);
"#;

fn shop() -> (Schema, Matrix) {
    compiled(MODELS, RULES)
}

fn compiled(models: &str, rules: &str) -> (Schema, Matrix) {
    let source = |name: &str, text: &str| Source {
        name: name.into(),
        text: text.into(),
    };
    let c = compile_for(
        &[
            source("app.cedarschema", models),
            source("access.cedar", rules),
        ],
        Runtime::Atom,
    );
    let schema = c
        .schema
        .filter(|_| c.diagnostics.is_empty())
        .unwrap_or_else(|| panic!("{:?}", c.diagnostics));
    let matrix = Verifier::new(&schema, &Z3::default()).matrix();
    (schema, matrix)
}

fn get<'a>(s: &'a mut Screens, id: &str) -> &'a mut Screen {
    let ids: Vec<String> = s.screens.iter().map(|s| s.id.clone()).collect();
    s.screens
        .iter_mut()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("no {id} in {ids:?}"))
}

#[test]
fn the_rules_decide_the_screens() {
    let (schema, matrix) = shop();
    let mut s = suggest(&Rules::new(&schema, &matrix), &[]);

    assert_eq!(get(&mut s, "orders").roles, ["admin", "support"]);
    let mine = get(&mut s, "my-orders");
    assert_eq!(
        mine.roles,
        ["member", "customer"],
        "whoever is in the shop may order"
    );
    assert!(
        !mine.fields.contains(&"customer".into()),
        "it is always the reader: {:?}",
        mine.fields
    );
    assert!(!mine.fields.contains(&"note".into()), "{:?}", mine.fields);

    let order = get(&mut s, "order");
    assert_eq!(order.parts, ["OrderLine"]);
    assert_eq!(order.only["note"], ["admin", "support"]);
    assert_eq!(order.actions["update"], ["admin"]);

    let new = get(&mut s, "new-order");
    assert_eq!(new.fields, ["total", "note"], "the status starts by itself");
    assert_eq!(new.preset["customer"], "caller");
    assert_eq!(new.preset["createdAt"], "now");

    let edit = get(&mut s, "edit-order");
    assert!(
        !edit.fields.contains(&"customer".into()),
        "it decides access"
    );

    assert!(
        s.screens.iter().all(|s| s.model != "OrderLine"),
        "lines show on their order's page"
    );
    assert!(
        !s.screens
            .iter()
            .any(|s| s.model == "Item" && s.kind == Kind::Create),
        "only a device creates items"
    );
}

#[test]
fn people_without_a_role_share_and_fill_sets() {
    let (schema, matrix) = compiled(GARAGE_MODELS, GARAGE_RULES);
    let rules = Rules::new(&schema, &matrix);
    let mut s = suggest(&rules, &[]);
    let all = ["member", "admin"];
    assert_eq!(rules.people(), all);

    let car = get(&mut s, "car");
    assert_eq!(car.roles, all);
    assert_eq!(car.actions["share"], all);
    assert_eq!(car.parts, ["Repair"]);
    let shares = rules.shares("Car");
    assert_eq!(shares.len(), 1, "{shares:?}");
    assert_eq!(shares[0].0, "borrower");
    assert_eq!(shares[0].1, ["read Car, Repair", "create Repair"]);
    assert!(rules.shares("Crew").is_empty());

    assert_eq!(get(&mut s, "crew").actions["mechanics"], all);
    let new = get(&mut s, "new-car");
    assert_eq!(new.fields, ["plate"]);
    assert_eq!(new.preset["keeper"], "caller");
    assert_eq!(new.preset["modifiedAt"], "now");
    let edit = get(&mut s, "edit-car");
    assert_eq!(edit.fields, ["plate"]);
    assert_eq!(edit.preset["modifiedAt"], "now");
    assert!(s.screens.iter().all(|s| s.model != "Repair"));
    assert_eq!(check(&s, &rules), []);

    // What a plan leaves out is said.
    get(&mut s, "car").actions.shift_remove("share");
    get(&mut s, "crew").actions.shift_remove("mechanics");
    let found = check(&s, &rules);
    let says = |what: &str| found.iter().any(|f| f.message.contains(what));
    assert!(
        found.len() == 2 && says("Car can be shared") && says("Crew.mechanics"),
        "{found:?}"
    );
}

#[test]
fn suggested_screens_pass_the_check_and_survive_the_file() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut all = vec![shop()];
    for name in ["fleet", "device-fleets", "grants", "projects"] {
        let p = project::load(&examples.join(name)).unwrap();
        let schema = p.schema.unwrap();
        let matrix = Verifier::new(&schema, &Z3::default()).matrix();
        all.push((schema, matrix));
    }
    for (schema, matrix) in &all {
        let rules = Rules::new(schema, matrix);
        let s = suggest(&rules, &[]);
        assert!(!s.screens.is_empty());
        assert_eq!(check(&s, &rules), []);
        assert_eq!(Screens::parse(&s.to_toml()).unwrap(), s);
    }
}

#[test]
fn the_check_finds_what_cannot_work() {
    let (schema, matrix) = shop();
    let rules = Rules::new(&schema, &matrix);
    let after = |change: &dyn Fn(&mut Screens)| -> Vec<Finding> {
        let mut s = suggest(&rules, &[]);
        change(&mut s);
        check(&s, &rules)
    };
    // Each problem is found, and its fix takes it away and leaves none.
    let problem = |change: &dyn Fn(&mut Screens), says: &str| {
        let mut s = suggest(&rules, &[]);
        change(&mut s);
        let found = check(&s, &rules);
        let it = found
            .iter()
            .find(|f| f.level == Level::Problem && f.message.contains(says));
        let it = it.unwrap_or_else(|| panic!("{says}: {found:?}"));
        assert!(it.fix.is_some(), "no fix: {it:?}");
        fix_all(&mut s, &rules);
        let left: Vec<_> = check(&s, &rules)
            .into_iter()
            .filter(|f| f.level == Level::Problem)
            .collect();
        assert_eq!(left, [], "{says}: the fixes left problems");
    };
    problem(
        &|s| {
            let update = vec!["support".to_string()];
            get(s, "order").actions.insert("update".into(), update);
        },
        "support may never update Order",
    );
    problem(
        &|s| get(s, "my-orders").fields.push("note".into()),
        "customer may never read Order.note",
    );
    problem(
        &|s| get(s, "orders").fields.push("totl".into()),
        "Order has no field totl",
    );
    problem(
        &|s| get(s, "orders").roles.push("boss".into()),
        "there is no role boss",
    );
    problem(&|s| get(s, "new-order").fields.clear(), "total is required");
    problem(
        &|s| {
            get(s, "new-order").preset["customer"] = "now".into();
        },
        "customer cannot be preset to now",
    );
    problem(
        &|s| get(s, "order").parts.push("Item".into()),
        "Item has no reference to Order",
    );

    let found = after(&|s| s.screens.retain(|s| s.kind != Kind::Create));
    assert_eq!(found.len(), 1, "a button without its form: {found:?}");
    assert!(found[0].message.contains("may create Order"), "{found:?}");
    let found = after(&|s| s.screens.retain(|s| s.model != "Item"));
    assert_eq!(found.len(), 2, "read and update: {found:?}");
    assert!(found.iter().all(|f| f.level == Level::Note));
}

#[test]
fn a_screen_left_out_is_taken_again_beside_those_of_its_model() {
    let (schema, matrix) = shop();
    let rules = Rules::new(&schema, &matrix);
    let suggested = suggest(&rules, &[]);
    let ids = |s: &Screens| s.screens.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    let mut s = suggested.clone();
    let order = get(&mut s, "order").clone();
    s.remove("order");
    assert_eq!(s.screens.len(), suggested.screens.len() - 1);
    assert!(!ids(&s).contains(&"order".into()));
    s.add(order.clone());
    assert_eq!(*get(&mut s, "order"), order);
    let models: Vec<_> = s.screens.iter().map(|s| &s.model).collect();
    let mut once = models.clone();
    once.dedup();
    let all: std::collections::BTreeSet<_> = models.iter().collect();
    assert_eq!(once.len(), all.len(), "{models:?}");
}

#[test]
fn access_is_said_once_for_everyone_and_then_what_a_role_may_beyond_it() {
    let (schema, matrix) = shop();
    let said = Rules::new(&schema, &matrix).said();
    let order = said.iter().find(|s| s.model == "Order").unwrap();
    let of = |who: &str| -> Vec<(Option<&str>, String)> {
        let who = order.who.iter().find(|w| w.0 == who);
        let may = who.map(|w| &w.1[..]).unwrap_or_default();
        may.iter()
            .map(|m| (m.when.as_deref(), m.actions.join(", ")))
            .collect()
    };
    let mine = Some("customer is the caller");
    assert_eq!(of("Everyone"), [(mine, "read, create".into())]);
    assert_eq!(of("support"), [(None, "read".into())]);
    assert_eq!(of("admin"), [(None, "read, update".into())]);
    assert_eq!(of("customer"), []);
    // Nor the callers and files every app has.
    let models: Vec<&str> = said.iter().map(|s| s.model.as_str()).collect();
    assert_eq!(models, ["Item", "Order", "OrderLine"]);
    // Each role has at least what everyone has.
    let all = said.iter().flat_map(|s| &s.who).flat_map(|w| &w.1);
    assert!(all.clone().all(|m| m.except.is_empty()), "{said:?}");
}

#[test]
fn what_everyone_may_is_not_said_of_a_role_that_is_forbidden_it() {
    let rules = r#"
permit (principal, action in [Action::"read", Action::"create", Action::"update"], resource is Item);
permit (principal, action == Action::"delete", resource is Item)
when { resource.name == "old" };
permit (principal, action == Action::"delete", resource is Item)
when { principal in resource.shop.admin };
forbid (principal, action == Action::"read", resource is Item)
when { principal in resource.shop.customer };
forbid (principal, action == Action::"update", resource is Item)
when { principal in resource.shop.customer && resource.price == 0 };
"#;
    assert_eq!(
        items(rules),
        [
            "Everyone: read, update: always: customer",
            "Everyone: create: always: ",
            "Everyone: delete: name is \"old\": ",
            "admin: delete: always: ",
            "customer: update: not (price is 0): ",
        ]
    );
}

#[test]
fn what_everyone_may_is_said_where_they_read_nothing_too() {
    let rules = r#"
permit (principal, action == Action::"read", resource is Item)
when { principal in resource.shop.admin };
permit (principal, action == Action::"create", resource is Item);
forbid (principal, action == Action::"create", resource is Item)
when { principal in resource.shop.customer };
"#;
    assert_eq!(
        items(rules),
        [
            "Everyone: create: always: customer",
            "admin: read: always: "
        ]
    );
}

#[test]
fn a_model_that_nobody_reads_is_said_when_someone_may_do_more() {
    let rules = r#"
permit (principal, action == Action::"create", resource is Item)
when { principal in resource.shop.customer };
"#;
    assert_eq!(items(rules), ["customer: create: always: "]);

    // But not Atom's own, which nobody reads either.
    let models = format!(
        "{MODELS}\nentity Platform;\n\
         action create_tenant appliesTo {{ principal: [Human], resource: [Platform] }};"
    );
    let rules = format!(
        "{rules}\npermit (principal, action == Action::\"create_tenant\", resource is Platform);"
    );
    let (schema, matrix) = compiled(&models, &rules);
    let all = Rules::new(&schema, &matrix);
    assert!(all.can("Platform", "create_tenant", "customer"));
    let models: Vec<String> = all.said().into_iter().map(|s| s.model).collect();
    assert_eq!(models, ["Item"]);
}

#[test]
fn what_is_said_gives_back_what_each_role_may() {
    for (models, rules) in [(MODELS, RULES), (GARAGE_MODELS, GARAGE_RULES)] {
        let (schema, matrix) = compiled(models, rules);
        gives_back(&schema, &matrix);
    }
}

/// Each role's access as the solver has it can be read off what is said: from
/// the role's own line, or else from everyone's unless that excepts the role.
fn gives_back(schema: &Schema, matrix: &Matrix) {
    let rules = Rules::new(schema, matrix);
    let said = rules.said();
    let own = |m: &&Model| m.origin == Origin::Project && !m.join && m.principal.is_none();
    for m in schema.models.values().filter(own) {
        let who = said.iter().find(|s| s.model == m.name).map(|s| &s.who[..]);
        for role in &schema.roles {
            for action in ["read", "create", "update", "delete"] {
                let line = |of: &str| {
                    let mut may = who?.iter().filter(|w| w.0 == of).flat_map(|w| &w.1);
                    may.find(|m| m.actions.iter().any(|a| a == action) && !m.except.contains(role))
                };
                let found = line(role).or_else(|| line("Everyone"));
                let is = match rules.access(&m.name, action, role) {
                    Access::Yes => Some(None),
                    Access::When(ways) => Some(Some(either(ways))),
                    Access::No | Access::Unknown => None,
                };
                assert_eq!(
                    found.map(|m| m.when.clone()),
                    is,
                    "{} {role} {action}",
                    m.name
                );
            }
        }
    }
}

/// What the page says of `Item` under `rules`: who, what, when and but whom.
fn items(rules: &str) -> Vec<String> {
    let (schema, matrix) = compiled(MODELS, rules);
    gives_back(&schema, &matrix);
    let said = Rules::new(&schema, &matrix).said();
    let item = said.iter().find(|s| s.model == "Item").unwrap();
    let mut lines = Vec::new();
    for (who, may) in &item.who {
        for m in may {
            let when = m.when.as_deref().unwrap_or("always");
            let (actions, except) = (m.actions.join(", "), m.except.join(", "));
            lines.push(format!("{who}: {actions}: {when}: {except}"));
        }
    }
    lines
}

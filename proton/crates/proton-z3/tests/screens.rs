//! The screens suggested from the rules, and the check of changed ones.

use proton_core::project;
use proton_core::schema::{compile_for, Runtime, Schema, Source};
use proton_core::screens::{check, choices, suggest, Finding, Kind, Level, Rules, Screen, Screens};
use proton_core::verify::{Matrix, Verifier};
use proton_z3::Z3;
use std::path::Path;

const MODELS: &str = r#"
@tenant
entity Shop {
  name: String,
  @includes("support") admin: Role,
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

fn shop() -> (Schema, Matrix) {
    let source = |name: &str, text: &str| Source {
        name: name.into(),
        text: text.into(),
    };
    let c = compile_for(
        &[
            source("app.cedarschema", MODELS),
            source("access.cedar", RULES),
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
    let mut s = suggest(&Rules::new(&schema, &matrix));

    assert_eq!(get(&mut s, "orders").roles, ["admin", "support"]);
    let mine = get(&mut s, "my-orders");
    assert_eq!(mine.roles, ["customer"]);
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
    assert_eq!(new.fields, ["note", "total"], "the status starts by itself");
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
        let s = suggest(&rules);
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
        let mut s = suggest(&rules);
        change(&mut s);
        check(&s, &rules)
    };
    let problem = |change: &dyn Fn(&mut Screens), says: &str| {
        let found = after(change);
        assert!(
            found
                .iter()
                .any(|f| f.level == Level::Problem && f.message.contains(says)),
            "{says}: {found:?}"
        );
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
fn changes_by_hand_keep_to_the_rules() {
    let (schema, matrix) = shop();
    let rules = Rules::new(&schema, &matrix);
    let suggested = suggest(&rules);
    let sound = |s: &Screens| {
        let found = check(s, &rules);
        let bad: Vec<_> = found.iter().filter(|f| f.level == Level::Problem).collect();
        assert!(bad.is_empty(), "{bad:?}");
    };
    let mut s = suggested.clone();

    // The customer joins the list of every order, but not for the note.
    let orders = get(&mut s, "orders");
    assert_eq!(
        choices(orders, &rules).roles,
        ["admin", "customer", "support"]
    );
    orders.toggle_role("customer", &rules);
    assert_eq!(orders.only["note"], ["admin", "support"]);
    sound(&s);
    get(&mut s, "orders").toggle_role("customer", &rules);
    assert!(
        get(&mut s, "orders").only.is_empty(),
        "everyone left sees it"
    );

    // Only an admin can be given the update button.
    let can = choices(get(&mut s, "order"), &rules);
    let update = can.actions.iter().find(|a| a.0 == "update").unwrap();
    assert_eq!(update.1, ["admin"]);
    assert_eq!(can.parts, ["OrderLine"]);
    let order = get(&mut s, "order");
    order.toggle_field("note", &rules);
    assert!(!order.fields.contains(&"note".into()) && order.only.is_empty());
    order.toggle_field("note", &rules);
    assert_eq!(order.only["note"], ["admin", "support"]);

    let new = choices(get(&mut s, "new-order"), &rules);
    assert_eq!(new.required, ["total"]);

    // A role without a UI, and then with one again.
    s.toggle_person("customer", &suggested, &rules);
    assert!(s
        .screens
        .iter()
        .all(|s| !s.roles.contains(&"customer".into())));
    assert!(s.screens.iter().all(|s| s.id != "my-orders"));
    let found = check(&s, &rules);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].message, "no screen is for customer");
    s.toggle_person("customer", &suggested, &rules);
    assert_eq!(get(&mut s, "my-orders").roles, ["customer"]);
    assert_eq!(get(&mut s, "my-orders").actions["create"], ["customer"]);
    sound(&s);
    assert_eq!(s.screens.len(), suggested.screens.len());
}

//! End-to-end verification against Z3: the examples, and small schemas that
//! pin down the semantics.

use proton_core::project;
use proton_core::schema::{compile, Source};
use proton_core::screens::Rules;
use proton_core::verify::{parse_props, Cell, CellKind, Finding, Status, Verifier, NO_ROLE};
use proton_z3::Z3;
use std::collections::BTreeSet;
use std::path::Path;

fn example(name: &str) -> project::Project {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    let p = project::load(&dir).expect("example loads");
    assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    p
}

fn prove(p: &project::Project) -> Vec<Finding> {
    let z3 = Z3::default();
    let v = Verifier::new(p.schema.as_ref().unwrap(), &z3);
    let mut f = v.builtins();
    f.extend(v.properties(&p.props));
    f
}

fn refuted(fs: &[Finding]) -> BTreeSet<String> {
    fs.iter()
        .filter(|f| f.status == Status::Refuted)
        .map(|f| f.id.clone())
        .collect()
}

#[test]
fn projects_example_finds_the_escalations() {
    let fs = prove(&example("projects"));
    let expected: BTreeSet<String> = [
        "builtin.no_self_grant.Project.owner.read",
        "builtin.no_self_grant.Project.owner.update",
        "builtin.no_self_grant.Project.owner.delete",
        "builtin.no_self_grant.Project.members.read",
        // What the project's people may do on its tasks.
        "builtin.no_self_grant.Project.owner.Task.read",
        "builtin.no_self_grant.Project.owner.Task.update",
        "builtin.no_self_grant.Project.owner.Task.delete",
        "builtin.no_self_grant.Project.members.Task.read",
        "builtin.no_self_grant.Task.assignee.update",
        "builtin.no_self_grant.Task.project.read",
        "builtin.no_self_grant.Task.project.update",
        "builtin.no_self_grant.Task.project.delete",
        "builtin.writes_imply_reads.Task.update",
        "property.viewers never delete projects",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert_eq!(refuted(&fs), expected);
    for f in &fs {
        assert_ne!(f.status, Status::Unknown, "{}", f.id);
        if let Some(cx) = &f.counterexample {
            assert!(cx.cedar_agrees, "{}", f.title);
            assert!(cx.replay_agrees, "replay disagrees for {}", f.id);
        }
    }
}

#[test]
fn fixed_example_proves_everything() {
    let fs = prove(&example("projects-fixed"));
    assert!(refuted(&fs).is_empty(), "{:?}", refuted(&fs));
    assert!(fs.iter().all(|f| f.status == Status::Proved));
}

#[test]
fn diff_reports_exactly_the_changes() {
    let old = example("projects");
    let new = example("projects-fixed");
    let z3 = Z3::default();
    let fs = Verifier::new(new.schema.as_ref().unwrap(), &z3).diff(old.schema.as_ref().unwrap());
    let changed: BTreeSet<String> = refuted(&fs);
    let expected: BTreeSet<String> = [
        "diff.Project.update .members.lost",
        "diff.Project.update .owner.lost",
        "diff.Task.read.gained",
        "diff.Task.update .assignee.lost",
        "diff.Task.update .project.lost",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert_eq!(changed, expected);
    assert!(fs
        .iter()
        .filter_map(|f| f.counterexample.as_ref())
        .all(|c| c.replay_agrees && c.cedar_agrees));
}

/// A rule for the platform's own staff gives a tenant's roles nothing.
#[test]
fn matrix_leaves_the_platforms_staff_out() {
    let p = example("../../examples/shop");
    let z3 = Z3::default();
    let m = Verifier::new(p.schema.as_ref().unwrap(), &z3).matrix();
    let of = |role: &str| {
        let mut cells = m.cells.iter();
        let own = |c: &&Cell| c.model == "Human" && c.target == "update" && c.role == role;
        cells.find(own).unwrap().kind
    };
    assert_eq!(of("admin"), CellKind::Conditional);
    assert_eq!(of("member"), CellKind::Never);
}

/// What only an operation may do for someone is told, and is no button.
#[test]
fn matrix_says_when_only_an_operation_may() {
    let p = example("../../examples/shop");
    let schema = p.schema.as_ref().unwrap();
    let z3 = Z3::default();
    let m = Verifier::new(schema, &z3).matrix();
    let update = |c: &&Cell| c.model == "Item" && c.target == "update" && c.role == "member";
    let said = m.cells.iter().find(update).unwrap().condition.clone();
    assert_eq!(said.unwrap(), "context.operation == \"Item.reserve\"");
    let rules = Rules::new(schema, &m);
    assert!(rules.can("Item", "reserve", "member"));
    assert!(!rules.can("Item", "update", "member"));
}

#[test]
fn matrix_reads_roles_exactly() {
    let p = example("projects");
    let z3 = Z3::default();
    let m = Verifier::new(p.schema.as_ref().unwrap(), &z3).matrix();
    let cell = |model: &str, target: &str, role: &str| {
        m.cells
            .iter()
            .find(|c| c.model == model && c.target == target && c.role == role)
            .unwrap()
            .kind
    };
    assert_eq!(cell("Project", "read", "viewer"), CellKind::Always);
    assert_eq!(cell("Project", "update .budget", "editor"), CellKind::Never);
    assert_eq!(cell("Project", "delete", "editor"), CellKind::Conditional);
    // Whoever holds no role, and the app's own actions.
    assert_eq!(cell("Project", "create", NO_ROLE), CellKind::Never);
    let p = example("device-fleets");
    let m = Verifier::new(p.schema.as_ref().unwrap(), &z3).matrix();
    let of = |role: &str| {
        let mut cells = m.cells.iter();
        let own = |c: &&Cell| c.model == "Channel" && c.target == "publish" && c.role == role;
        cells.find(own).unwrap().kind
    };
    // It has a role of the name `member`, which is another row.
    assert_eq!(of("member"), CellKind::Conditional);
    assert_eq!(of(NO_ROLE), CellKind::Conditional);
    assert_eq!(cell("Workspace", "read", NO_ROLE), CellKind::Never);
}

fn schema(models: &str, policies: &str) -> proton_core::Schema {
    let c = compile(&[
        Source {
            name: "t.cedarschema".into(),
            text: models.into(),
        },
        Source {
            name: "t.cedar".into(),
            text: policies.into(),
        },
    ]);
    assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
    c.schema.unwrap()
}

/// Cedar makes rules check optional fields with `has` before reading them;
/// the solver, the evaluator and Cedar must agree on what a negated guard
/// grants when the field is unset.
#[test]
fn negated_has_guards_agree_across_backends() {
    let s = schema(
        r#"
        @tenant
        entity Org { name: String, member: Role };
        entity Doc { org: Org, level?: Long };
        "#,
        r#"
        permit (principal, action == Action::"read", resource is Doc)
        unless { resource has level && resource.level > 3 };
        "#,
    );
    let props = parse_props(
        &s,
        "p.cedar",
        r#"
        @always("reading needs a level")
        permit (principal, action == Action::"read", resource is Doc)
        when { resource has level };
        "#,
    )
    .unwrap();
    let z3 = Z3::default();
    let fs = Verifier::new(&s, &z3).properties(&props);
    // An unset level makes the guard false, so `unless` lets it through:
    // reading does NOT need a level. The counterexample must show it unset.
    assert_eq!(fs[0].status, Status::Refuted);
    let cx = fs[0].counterexample.as_ref().unwrap();
    assert!(cx.replay_agrees);
    assert!(cx.cedar_agrees);
}

#[test]
fn tenant_references_stay_in_the_tenant() {
    // A rule that reads through a reference cannot reach another tenant's
    // record, because references between tenant records are composite keys.
    let s = schema(
        r#"
        @tenant
        entity Org { name: String, admin: Role };
        entity Folder { org: Org };
        entity File { org: Org, folder: Folder };
        "#,
        r#"
        permit (principal, action == Action::"read", resource is File)
        when { principal in resource.org.admin };
        "#,
    );
    let props = parse_props(
        &s,
        "p.cedar",
        r#"
        @always("a readable file's folder is in the caller's tenant")
        permit (principal, action == Action::"read", resource is File)
        when { resource.folder.org == resource.org };
        "#,
    )
    .unwrap();
    let z3 = Z3::default();
    let fs = Verifier::new(&s, &z3).properties(&props);
    assert_eq!(fs[0].status, Status::Proved, "{}", fs[0].message);
}

/// The database ties a reference to the record's tenant only where the target
/// always has one: a person who belongs to no tenant, or to several, may be of
/// another one, and so may a tenant that a record names beside its own.
#[test]
fn what_no_key_ties_may_be_of_another_tenant() {
    let s = schema(
        r#"
        @tenant
        entity Org { name: String, admin: Role };
        entity Person in [Org] { org?: Org };
        entity File { org: Org, owner: Person, origin: Org };
        "#,
        r#"
        permit (principal, action == Action::"read", resource is File)
        when { principal in resource.org.admin };
        "#,
    );
    let props = parse_props(
        &s,
        "p.cedar",
        r#"
        @never("reading a file whose owner is of another tenant")
        permit (principal, action == Action::"read", resource is File)
        when { resource.owner has org && resource.owner.org != resource.org };

        @always("a readable file comes from its own tenant")
        permit (principal, action == Action::"read", resource is File)
        when { resource.origin == resource.org };
        "#,
    )
    .unwrap();
    let z3 = Z3::default();
    for f in Verifier::new(&s, &z3).properties(&props) {
        assert_eq!(f.status, Status::Refuted, "{}: {}", f.title, f.message);
        let cx = f.counterexample.expect("an example");
        assert!(cx.replay_agrees && cx.cedar_agrees, "{}", f.title);
    }
}

#[test]
fn hidden_fields_do_not_decide_reads() {
    // Only admins read `salary`, but whether a member can read the record
    // depends on it: listing the records would reveal the salary.
    let leaky = schema(
        r#"
        @tenant
        entity Org { name: String, admin: Role, member: Role };
        entity Job { org: Org, salary: Long };
        "#,
        r#"
        permit (principal, action == Action::"read", resource is Job)
        when { principal in resource.org.member && resource.salary < 100 };
        permit (principal, action == Action::"read.salary", resource is Job)
        when { principal in resource.org.admin };
        "#,
    );
    let z3 = Z3::default();
    let fs = Verifier::new(&leaky, &z3).builtins();
    let f = fs
        .iter()
        .find(|f| f.id == "builtin.no_hidden_read.Job.salary")
        .unwrap();
    assert_eq!(f.status, Status::Refuted, "{}", f.message);
    let cx = f.counterexample.as_ref().unwrap();
    assert!(cx.replay_agrees && cx.cedar_agrees);

    // Reading does not look at the salary: nothing to learn from a list.
    let tight = schema(
        r#"
        @tenant
        entity Org { name: String, admin: Role, member: Role };
        entity Job { org: Org, salary: Long };
        "#,
        r#"
        permit (principal, action == Action::"read", resource is Job)
        when { principal in resource.org.member };
        permit (principal, action == Action::"read.salary", resource is Job)
        when { principal in resource.org.admin };
        "#,
    );
    let fs = Verifier::new(&tight, &z3).builtins();
    let f = fs
        .iter()
        .find(|f| f.id == "builtin.no_hidden_read.Job.salary")
        .unwrap();
    assert_eq!(f.status, Status::Proved, "{}", f.message);
}

/// Changing, deleting and the app's own actions are not left to everyone in
/// the tenant: a rule without a condition is found, one that asks for a role,
/// an owner or a grant is not, and neither is one that says it means it.
#[test]
fn an_action_open_to_every_member_is_found() {
    let found = |skip: &str, rules: &str| {
        let models = format!(
            r#"
            @tenant
            entity Org {{ name: String, admin: Role }};
            entity User;
            {skip} entity Note in [Org] {{ org: Org, owner: User, body: String }};
            action "send" appliesTo {{ principal: [User], resource: [Note] }};
            "#
        );
        let z3 = Z3::default();
        let all = Verifier::new(&schema(&models, rules), &z3).builtins();
        let mine = all.into_iter().filter(|f| f.property == "open_to_members");
        mine.map(|f| (f.id.rsplit('.').next().unwrap().to_string(), f.status))
            .collect::<Vec<_>>()
    };
    let every = |status| {
        ["update", "delete", "send"]
            .map(|a| (a.to_string(), status))
            .to_vec()
    };
    let rule = |when: &str| {
        format!(
            r#"permit (principal, action in [Action::"read", Action::"update", Action::"delete", Action::"send"], resource is Note) {when};"#
        )
    };
    assert_eq!(found("", &rule("")), every(Status::Refuted));
    // Every caller here is a user, so this is no condition either.
    let anyone = rule("when { principal is User }");
    assert_eq!(found("", &anyone), every(Status::Refuted));
    for when in [
        "when { principal in resource.org.admin }",
        "when { resource.owner == principal }",
        r#"when { resource.body == "open" }"#,
    ] {
        assert_eq!(found("", &rule(when)), every(Status::Proved), "{when}");
    }
    let granted = r#"@grant("writer") permit (principal in ?principal, action in [Action::"read", Action::"update", Action::"delete", Action::"send"], resource is Note in ?resource);"#;
    assert_eq!(found("", granted), every(Status::Proved));
    let means_it = r#"@skip_open_to_members("a shared board")"#;
    assert_eq!(found(means_it, &rule("")), every(Status::Skipped));
}

/// A write sends the revision it read: rules that let someone write a record but
/// not read its revision are found, where the revision has a rule of its own.
#[test]
fn a_writer_who_cannot_read_the_revision_is_found() {
    let models = r#"
        @tenant
        entity Org { name: String, admin: Role };
        entity User;
        entity Note in [Org] { org: Org, owner: User, @revision version: Long };
    "#;
    let found = |rules: &str| {
        let z3 = Z3::default();
        let rules = format!(
            r#"permit (principal, action in [Action::"read", Action::"update"], resource is Note)
               when {{ resource.owner == principal }}; {rules}"#
        );
        let all = Verifier::new(&schema(models, &rules), &z3).builtins();
        let mine = (all.into_iter()).filter(|f| f.id.contains("reads.Note.version."));
        mine.map(|f| f.status).collect::<Vec<_>>()
    };
    let read = |when: &str| {
        format!(
            r#"permit (principal, action == Action::"read.version", resource is Note) when {{ {when} }};"#
        )
    };
    assert_eq!(found(""), []);
    let admins = read("principal in resource.org.admin");
    assert_eq!(found(&admins), [Status::Refuted]);
    let owners = read("principal in resource.org.admin || resource.owner == principal");
    assert_eq!(found(&owners), [Status::Proved]);
}

/// Every built-in property, with rules that break it and rules that keep it. A
/// property that no rules can break is no proof.
const BROKEN_AND_KEPT: [(&str, &str, &str); 5] = [
    (
        "writes_imply_reads",
        r#"permit (principal, action == Action::"delete", resource is Note)
           when { resource.owner == principal };
           permit (principal, action == Action::"read", resource is Note)
           when { principal in resource.org.admin };"#,
        r#"permit (principal, action in [Action::"read", Action::"delete"], resource is Note)
           when { resource.owner == principal };"#,
    ),
    (
        "open_to_members",
        r#"permit (principal, action in [Action::"read", Action::"update"], resource is Note);"#,
        r#"permit (principal, action == Action::"read", resource is Note);
           permit (principal, action == Action::"update", resource is Note)
           when { principal in resource.org.admin };"#,
    ),
    (
        "no_self_grant",
        r#"permit (principal, action in [Action::"read", Action::"update"], resource is Note)
           when { principal in resource.org.admin || resource.owner == principal };"#,
        r#"permit (principal, action in [Action::"read", Action::"update"], resource is Note)
           when { principal in resource.org.admin || resource.owner == principal };
           permit (principal, action == Action::"update.owner", resource is Note)
           when { resource.owner == principal };"#,
    ),
    (
        "no_hidden_read",
        r#"permit (principal, action == Action::"read", resource is Note)
           when { resource.score > 5 };
           permit (principal, action == Action::"read.score", resource is Note)
           when { principal in resource.org.admin };"#,
        r#"permit (principal, action == Action::"read", resource is Note)
           when { resource.owner == principal };
           permit (principal, action == Action::"read.score", resource is Note)
           when { principal in resource.org.admin };"#,
    ),
    (
        "no_dead_rules",
        r#"permit (principal, action == Action::"read", resource is Note)
           when { resource.owner == principal };
           forbid (principal, action == Action::"read", resource is Note)
           when { resource.owner == principal };"#,
        r#"permit (principal, action == Action::"read", resource is Note)
           when { resource.owner == principal };
           forbid (principal, action == Action::"read", resource is Note)
           when { resource.score < 0 };"#,
    ),
];

#[test]
fn every_built_in_property_can_fail() {
    let models = r#"
        @tenant
        entity Org { name: String, admin: Role };
        entity User;
        entity Note in [Org] { org: Org, owner: User, score: Long };
    "#;
    let z3 = Z3::default();
    let status = |property: &str, rules: &str| {
        let all = Verifier::new(&schema(models, rules), &z3).builtins();
        let mine: Vec<Status> = (all.iter().filter(|f| f.property == property))
            .map(|f| f.status)
            .collect();
        assert!(!mine.is_empty(), "{property}: nothing asked");
        mine
    };
    for (property, broken, kept) in BROKEN_AND_KEPT {
        let refuted = status(property, broken).contains(&Status::Refuted);
        assert!(refuted, "{property}: not found in {broken}");
        let held = status(property, kept);
        assert!(
            held.iter().all(|s| *s == Status::Proved),
            "{property}: {held:?}"
        );
    }

    // The properties there are, by what the shipped apps are asked.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let asked: BTreeSet<String> = [
        "examples/magistrala",
        "examples/proton-app",
        "proton/examples/projects",
    ]
    .iter()
    .flat_map(|app| {
        let p = project::load(&root.join(app)).unwrap();
        Verifier::new(&p.schema.unwrap(), &z3).builtins()
    })
    .map(|f| f.property)
    .collect();
    let rows: BTreeSet<String> = BROKEN_AND_KEPT.map(|(p, ..)| p.to_string()).into();
    assert_eq!(asked, rows, "each built-in property has a row above");
}

#[test]
fn grants_example_proves_everything() {
    let fs = prove(&example("grants"));
    assert!(refuted(&fs).is_empty(), "{:?}", refuted(&fs));
    assert!(fs.iter().all(|f| f.status != Status::Unknown));
}

/// Grants are data, so the solver may assume any of them. A template that
/// lets a caller update what no rule lets them read is found, and the
/// counterexample, with its grant, replays through Cedar and the evaluator.
#[test]
fn a_grant_that_breaks_a_property_is_found_with_its_row() {
    let s = schema(
        r#"
        @tenant entity Shop { name: String, member: Role };
        entity User;
        entity Rack in [Shop] { shop: Shop, name: String };
        entity Machine in [Shop, Rack] { shop: Shop, rack: Rack, name: String };
        "#,
        r#"
        permit (principal, action == Action::"read", resource is Machine)
        when { principal in resource.shop.member && resource.name == "public" };
        @grant("operator")
        permit (principal in ?principal, action == Action::"update", resource is Machine in ?resource);
        "#,
    );
    let z3 = Z3::default();
    let fs = Verifier::new(&s, &z3).builtins();
    let f = fs
        .iter()
        .find(|f| f.id == "builtin.writes_imply_reads.Machine.update")
        .expect("the property is checked");
    assert_eq!(f.status, Status::Refuted, "{f:?}");
    let cx = f.counterexample.as_ref().expect("a counterexample");
    assert!(
        !cx.decoded.world.grants.is_empty(),
        "the counterexample holds the grant"
    );
    assert!(cx.replay_agrees && cx.cedar_agrees, "{:?}", cx.steps);
}

/// A property says whether grants count: "nobody reads machines" is refuted
/// (an admin may grant viewer), and holds `@without_grants`.
#[test]
fn properties_hold_with_or_without_grants() {
    let p = example("grants");
    let props = parse_props(
        p.schema.as_ref().unwrap(),
        "t.props.cedar",
        r#"
        @never("nobody reads machines")
        permit (principal, action == Action::"read", resource is Machine);

        @never("roles alone show no machine")
        @without_grants
        permit (principal, action == Action::"read", resource is Machine);
        "#,
    )
    .unwrap();
    let z3 = Z3::default();
    let fs = Verifier::new(p.schema.as_ref().unwrap(), &z3).properties(&props);
    let status = |name: &str| fs.iter().find(|f| f.title == name).map(|f| f.status);
    assert_eq!(status("nobody reads machines"), Some(Status::Refuted));
    assert_eq!(status("roles alone show no machine"), Some(Status::Proved));
}

/// A built-in property skipped on one attribute is skipped for that field
/// only; the same property is still checked for the others.
/// A sensor in a room: rooms and sensors are granted, a sensor's readings go
/// with it, and it has an action of its own. `rule` says who may move one.
fn moved(rule: &str) -> Vec<Finding> {
    let s = schema(
        r#"
        @tenant entity Site { name: String, mover: Role, member: Role };
        entity User;
        entity Room { site: Site };
        entity Sensor in [Room] { site: Site, room?: Room, owner: User };
        entity Reading in [Sensor] { site: Site, sensor: Sensor };
        action "calibrate" appliesTo { principal: [User], resource: [Sensor] };
        "#,
        &format!(
            r#"
            @grant("keeper")
            permit (principal in ?principal, action in [Action::"read", Action::"update"], resource is Sensor in ?resource);
            permit (principal, action in [Action::"read", Action::"update"], resource is Sensor)
            when {{ resource.owner == principal }};
            forbid (principal, action == Action::"update.owner", resource is Sensor);
            @grant("fitter")
            permit (principal in ?principal, action == Action::"calibrate", resource is Sensor in ?resource);
            @grant("reader")
            permit (principal in ?principal, action == Action::"read", resource is Reading in ?resource);
            {rule}
            "#
        ),
    );
    let z3 = Z3::default();
    let mut fs = Verifier::new(&s, &z3).builtins();
    fs.retain(|f| f.id.starts_with("builtin.no_self_grant.Sensor.room."));
    for f in &fs {
        assert_ne!(f.status, Status::Unknown, "{}", f.id);
        if let Some(cx) = &f.counterexample {
            assert!(
                cx.replay_agrees && cx.cedar_agrees,
                "{}: {:#?}",
                f.id,
                cx.steps
            );
        }
    }
    fs
}

#[test]
fn moving_a_record_cannot_grant_what_comes_with_the_place() {
    let gains = |rule: &str| -> Vec<String> {
        let id = |id: String| id["builtin.no_self_grant.Sensor.room.".len()..].to_string();
        refuted(&moved(rule)).into_iter().map(id).collect()
    };
    // Whoever keeps one sensor takes it to a room where they have more. They
    // read and update it already, by what no lost role takes from them.
    assert_eq!(gains(""), ["Reading.read", "calibrate"]);
    // A role that the field's own rule asks for is trusted with it.
    let by_role = r#"permit (principal, action == Action::"update.room", resource is Sensor)
        when { principal in resource.site.mover };"#;
    assert_eq!(gains(by_role), [""; 0]);
    let unless = r#"permit (principal, action == Action::"update.room", resource is Sensor);
        forbid (principal, action == Action::"update.room", resource is Sensor)
        unless { principal in resource.site.mover };"#;
    assert_eq!(gains(unless), [""; 0]);
    // A rule that asks for none is not.
    let by_owner = r#"permit (principal, action == Action::"update.room", resource is Sensor)
        when { resource.owner == principal };"#;
    assert_eq!(gains(by_owner), ["Reading.read", "calibrate"]);
}

/// A letter in a circle, whose members and keeper `rules` lets read it. A
/// clerk writes both. What that gives a clerk on its letters.
fn named(rules: &str, skip: &str) -> Vec<String> {
    let s = schema(
        &format!(
            r#"
            @tenant entity Shop {{ name: String, clerk: Role, member: Role }};
            entity User;
            entity Circle in [Shop] {{ shop: Shop, {skip} members: Set<User>, keeper: User }};
            entity Letter in [Shop] {{ shop: Shop, circle: Circle }};
            "#
        ),
        &format!(
            r#"
            permit (principal, action in [Action::"read", Action::"update"], resource is Circle)
            when {{ principal in resource.shop.clerk }};
            {rules}
            "#
        ),
    );
    let z3 = Z3::default();
    let mut fs = Verifier::new(&s, &z3).builtins();
    fs.retain(|f| f.id.starts_with("builtin.no_self_grant.Circle."));
    // The circle itself is read by role alone.
    assert!(!fs.is_empty());
    for f in &fs {
        assert_ne!(f.status, Status::Unknown, "{}", f.id);
        if let Some(cx) = &f.counterexample {
            assert!(
                cx.replay_agrees && cx.cedar_agrees,
                "{}: {:#?}",
                f.id,
                cx.steps
            );
        }
    }
    let id = |id: String| id["builtin.no_self_grant.Circle.".len()..].to_string();
    refuted(&fs).into_iter().map(id).collect()
}

#[test]
fn naming_callers_cannot_grant_what_is_decided_by_them_elsewhere() {
    let members = r#"permit (principal, action == Action::"read", resource is Letter)
        when { resource.circle.members.contains(principal) };"#;
    assert_eq!(named(members, ""), ["members.Letter.read"]);
    let keeper = r#"permit (principal, action == Action::"read", resource is Letter)
        when { resource.circle.keeper == principal };"#;
    assert_eq!(named(keeper, ""), ["keeper.Letter.read"]);
    // Asked for by a rule of its own, the role is still lost one day.
    let own = r#"permit (principal, action == Action::"update.members", resource is Circle)
        when { principal in resource.shop.clerk };"#;
    assert_eq!(
        named(&format!("{members}{own}"), ""),
        ["members.Letter.read"]
    );
    // Asking for the role as well does not help: they gain while they hold it.
    let both = r#"permit (principal, action == Action::"read", resource is Letter)
        when { principal in resource.shop.clerk && resource.circle.members.contains(principal) };"#;
    assert_eq!(named(both, ""), ["members.Letter.read"]);
    // The keeper gains nothing, who reads them already.
    let theirs = r#"permit (principal, action == Action::"update.members", resource is Circle)
        when { resource.keeper == principal };
        forbid (principal, action == Action::"update.keeper", resource is Circle);"#;
    assert_eq!(named(&format!("{members}{keeper}{theirs}"), ""), [""; 0]);
    // Nor who may not be in what they change: the rule holds after it, too.
    let others = r#"permit (principal, action == Action::"update.members", resource is Circle)
        when { !resource.members.contains(principal) };"#;
    assert_eq!(named(&format!("{members}{others}"), ""), [""; 0]);
    let skip = r#"@skip_no_self_grant("clerks look after the circles")"#;
    assert_eq!(named(members, skip), [""; 0]);
}

/// What `no_self_grant` refutes of an app, by examples that replay.
fn gains(models: &str, rules: &str) -> Vec<String> {
    let s = schema(
        &format!("@tenant entity Shop {{ name: String, clerk: Role, member: Role }};\n{models}"),
        rules,
    );
    let z3 = Z3::default();
    let mut fs = Verifier::new(&s, &z3).builtins();
    fs.retain(|f| f.property == "no_self_grant");
    for f in &fs {
        assert_ne!(f.status, Status::Unknown, "{}", f.id);
        if let Some(cx) = &f.counterexample {
            assert!(
                cx.replay_agrees && cx.cedar_agrees && !cx.steps.is_empty(),
                "{}: {:#?}",
                f.id,
                cx.steps
            );
        }
    }
    let id = |id: String| id["builtin.no_self_grant.".len()..].to_string();
    refuted(&fs).into_iter().map(id).collect()
}

/// A record that says who is in a circle: whoever may make one could name
/// themselves, and read the circle's letters.
#[test]
fn making_a_link_cannot_grant_what_the_set_decides() {
    let models = r#"
        entity User;
        entity Circle in [Shop] { shop: Shop, open: Bool, keeper: User, @through("CircleMember") members: Set<User> };
        entity CircleMember in [Shop] { shop: Shop, circle: Circle, user: User };
        entity Letter in [Shop] { shop: Shop, circle: Circle, author: User };"#;
    let of = |rules: &str| gains(models, rules);
    let read = r#"permit (principal, action == Action::"read", resource is Letter)
        when { resource.circle.open || resource.circle.keeper == principal || resource.circle.members.contains(principal) };"#;
    let link = |when: &str| {
        format!(
            r#"{read} permit (principal, action == Action::"create", resource is CircleMember) when {{ {when} }};"#
        )
    };
    let clerk = "principal in resource.shop.clerk";
    let gain = ["CircleMember.user.Letter.read"];
    assert_eq!(of(&link(clerk)), gain);
    let others = format!("{clerk} && resource.user != principal");
    assert_eq!(of(&link(&others)), [""; 0]);
    // Joining gives nothing where one reads the letters without it.
    assert_eq!(
        of(&link("resource.user == principal && resource.circle.open")),
        [""; 0]
    );
    assert_eq!(of(&link("resource.circle.keeper == principal")), [""; 0]);
    // A new link adds the one it names, and nobody else.
    let by_author = |when: &str| {
        of(&format!(
            r#"permit (principal, action == Action::"read", resource is Letter)
            when {{ resource.circle.members.contains(resource.author) }};
            permit (principal, action == Action::"create", resource is CircleMember) when {{ {when} }};
            forbid (principal, action == Action::"read", resource is Letter) when {{ resource.author == principal }};"#
        ))
    };
    assert_eq!(by_author(clerk), gain);
    assert_eq!(by_author("resource.user == principal"), [""; 0]);
    // Nor does changing a link put its writer in a circle.
    let change = |more: &str| {
        of(&format!(
            r#"{read} permit (principal, action in [Action::"read", Action::"update"], resource is CircleMember) when {{ {clerk} }}; {more}"#
        ))
    };
    assert_eq!(
        change(""),
        [
            "CircleMember.circle.update in Circle",
            "CircleMember.user.update in Circle"
        ]
    );
    let locked = r#"forbid (principal, action in [Action::"update.user", Action::"update.circle"], resource is CircleMember);"#;
    assert_eq!(change(locked), [""; 0]);
}

/// What is granted to a team reaches whoever is in it, so nobody puts
/// themselves in one, by whichever record says who is.
#[test]
fn nobody_puts_themselves_in_a_group_with_grants() {
    let models = r#"
        entity Team in [Shop] { shop: Shop, @through("TeamMember") members: Set<User> };
        entity User in [Team] { @through("TeamMember") teams: Set<Team> };
        entity TeamMember in [Shop] { shop: Shop, team: Team, user: User };
        entity Letter in [Shop] { shop: Shop };"#;
    let grant = r#"@grant("reader") permit (principal in ?principal, action == Action::"read", resource is Letter in ?resource);"#;
    let of = |rules: &str| gains(models, &format!("{grant} {rules}"));
    assert_eq!(of(""), [""; 0]);
    // From the team's side, where a rule does not see who is added: only
    // whoever is in it already gains nothing.
    let team = |when: &str| {
        of(&format!(
            r#"permit (principal, action in [Action::"read", Action::"update"], resource is Team) when {{ {when} }};"#
        ))
    };
    assert_eq!(
        team("principal in resource.shop.clerk"),
        ["Team.members.update in Team"]
    );
    assert_eq!(team("resource.members.contains(principal)"), [""; 0]);
    // Nor whoever may not be in one that they change.
    assert_eq!(team("!resource.members.contains(principal)"), [""; 0]);
    // From the caller's.
    let own = r#"permit (principal, action in [Action::"read", Action::"update"], resource is User) when { principal == resource };"#;
    assert_eq!(of(own), ["User.teams.update in Team"]);
    let locked = r#"forbid (principal, action == Action::"update.teams", resource is User);"#;
    assert_eq!(of(&format!("{own} {locked}")), [""; 0]);
    // By a link.
    let link = |when: &str| {
        of(&format!(
            r#"permit (principal, action == Action::"create", resource is TeamMember) when {{ {when} }};"#
        ))
    };
    let clerk = "principal in resource.shop.clerk";
    assert_eq!(link(clerk), ["TeamMember.user.new in Team"]);
    assert_eq!(
        link(&format!("{clerk} && resource.user != principal")),
        [""; 0]
    );
    assert_eq!(link("resource.team.members.contains(principal)"), [""; 0]);
    // Without grants a team gives nothing that no rule says.
    let rules = r#"permit (principal, action == Action::"create", resource is TeamMember);"#;
    assert_eq!(gains(models, rules), [""; 0]);
}

/// A caller in one group, by a reference: a device in a fleet.
#[test]
fn a_caller_does_not_choose_its_own_group() {
    let models = r#"
        entity Fleet in [Shop] { shop: Shop };
        entity Device in [Fleet] { fleet?: Fleet };
        entity Letter in [Shop] { shop: Shop };"#;
    let of = |when: &str| {
        gains(
            models,
            &format!(
                r#"@grant("reader") permit (principal in ?principal, action == Action::"read", resource is Letter in ?resource);
                permit (principal, action in [Action::"read", Action::"update"], resource is Device) when {{ {when} }};"#
            ),
        )
    };
    assert_eq!(
        of("principal == resource"),
        ["Device.fleet.update in Fleet"]
    );
    assert_eq!(
        of("principal == resource && !(resource has fleet)"),
        [""; 0]
    );
    assert_eq!(of("principal != resource && resource has fleet"), [""; 0]);
}

#[test]
fn a_property_skipped_on_an_attribute_is_skipped_for_that_field_only() {
    let s = schema(
        r#"
        @tenant entity Shop { name: String, member: Role };
        entity User;
        entity Ticket in [Shop] {
          shop: Shop,
          @skip_no_self_grant("assigning is how one takes a ticket") assignee?: User,
          reviewer?: User,
        };
        "#,
        r#"
        permit (principal, action in [Action::"read", Action::"update"], resource is Ticket)
        when { principal in resource.shop.member && ((resource has assignee && resource.assignee == principal) || (resource has reviewer && resource.reviewer == principal)) };
        "#,
    );
    let z3 = Z3::default();
    let fs = Verifier::new(&s, &z3).builtins();
    let status = |id: &str| fs.iter().find(|f| f.id == id).map(|f| f.status);
    assert_eq!(
        status("builtin.no_self_grant.Ticket.assignee.read"),
        Some(Status::Skipped)
    );
    // Checked, not skipped (and it holds: writing a reviewer takes being one
    // already, or the assignee).
    assert_eq!(
        status("builtin.no_self_grant.Ticket.reviewer.read"),
        Some(Status::Proved)
    );
}

/// What nothing but a `forbid` without a condition speaks of is locked on
/// purpose; an action that no rule speaks of, or anything with a `forbid` for
/// some cases only, lacks its permit.
#[test]
fn what_a_forbid_locks_is_no_dead_rule() {
    let models = r#"
        @tenant entity Shop { name: String, admin: Role };
        entity Order { shop: Shop, paid: Bool, till?: Device };
        action "manage_access" appliesTo { principal: [User, Device], resource: [Order] };"#;
    let read = r#"permit (principal, action == Action::"read", resource is Order) when { principal in resource.shop.admin };"#;
    let lock = r#"forbid (principal, action == Action::"manage_access", resource is Order);"#;
    let dead = |rules: &str| {
        let s = schema(models, rules);
        let z3 = Z3::default();
        let found = Verifier::new(&s, &z3).builtins();
        refuted(&found)
    };
    let forgotten = BTreeSet::from(["builtin.no_dead_rules.Order.manage_access".to_string()]);
    assert_eq!(dead(read), forgotten);
    assert_eq!(dead(&format!("{read}{lock}")), BTreeSet::new());
    let paid = r#"forbid (principal, action == Action::"manage_access", resource is Order) when { resource.paid };"#;
    let devices =
        r#"forbid (principal is Device, action == Action::"manage_access", resource is Order);"#;
    for some in [paid, devices] {
        assert_eq!(dead(&format!("{read}{some}")), forgotten, "{some}");
        assert_eq!(dead(&format!("{read}{some}{lock}")), BTreeSet::new());
    }
    // A field with a rule of its own is changed by that rule alone.
    let update = r#"permit (principal, action == Action::"update", resource is Order) when { principal in resource.shop.admin };"#;
    let field = r#"forbid (principal, action == Action::"update.paid", resource is Order)"#;
    let rest = format!("{read}{update}{lock}{field}");
    assert_eq!(dead(&format!("{rest};")), BTreeSet::new());
    assert_eq!(
        dead(&format!("{rest} unless {{ !resource.paid }};")),
        BTreeSet::from(["builtin.no_dead_rules.Order.update .paid".to_string()])
    );
}

/// A property of several actions is proved for each, and what breaks it is
/// about the one that does.
#[test]
fn a_property_of_several_actions_is_proved_for_each() {
    let s = schema(
        r#"
        @tenant entity Shop { name: String, @includes("staff") admin: Role, staff: Role };
        entity Order { shop: Shop, paid: Bool };"#,
        r#"
        permit (principal, action in [Action::"read", Action::"update"], resource is Order) when { principal in resource.shop.staff };
        permit (principal, action == Action::"delete", resource is Order) when { principal in resource.shop.admin };"#,
    );
    let props = r#"
        @never("staff only read") @as("staff")
        permit (principal, action in [Action::"update", Action::"delete"], resource is Order);"#;
    let props = parse_props(&s, "access.props.cedar", props).expect("parses");
    let z3 = Z3::default();
    let found = Verifier::new(&s, &z3).properties(&props);
    let said: Vec<_> = found.iter().map(|f| (f.title.as_str(), f.status)).collect();
    assert_eq!(
        said,
        [
            ("staff only read (update)", Status::Refuted),
            ("staff only read (delete)", Status::Proved),
        ]
    );
}

fn with_operations(rules: &str) -> proton_core::Schema {
    let of = |name: &str, text: &str| Source {
        name: name.into(),
        text: text.into(),
    };
    let models = r#"
        @tenant entity Hall { name: String, @creator admin: Role, clerk: Role };
        entity Seat { hall: Hall, holder: Human };
        action "take", "clear" appliesTo { principal: [Human], resource: [Seat] };"#;
    let files = [of("app.cedarschema", models), of("app.cedar", rules)];
    let c = proton_core::schema::compile_for(&files, proton_core::schema::Runtime::Atom);
    c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics))
}

/// A request runs in one operation, and its name matches a pattern or not.
#[test]
fn a_request_runs_in_one_operation() {
    let s = with_operations(
        r#"permit (principal, action == Action::"update", resource is Seat)
           when { principal in resource.hall.clerk };"#,
    );
    let z3 = Z3::default();
    let status = |when: &str| {
        let props = format!(
            "@never(\"it\") permit (principal, action == Action::\"update\", resource is Seat) when {{ {when} }};"
        );
        let props = parse_props(&s, "access.props.cedar", &props).expect("parses");
        let f = Verifier::new(&s, &z3).properties(&props).remove(0);
        if let Some(cx) = &f.counterexample {
            assert!(cx.replay_agrees && cx.cedar_agrees, "{when}");
        }
        f.status
    };
    for never in [
        r#"context.operation == "Seat.take" && context.operation == "Seat.clear""#,
        r#"context.operation == "Seat.take" && !(context.operation like "Seat.*")"#,
        r#"context.operation like "Row.*" && context.operation == "Seat.take""#,
    ] {
        assert_eq!(status(never), Status::Proved, "{never}");
    }
    for may in [
        r#"context.operation == "Seat.take" && context.operation like "Seat.*""#,
        r#"context.operation != "Seat.take" && context.operation != "Seat.clear""#,
    ] {
        assert_eq!(status(may), Status::Refuted, "{may}");
    }
}

/// What a write in one operation leaves to its writer in another is found,
/// and the example names both.
#[test]
fn a_gain_from_one_operation_to_another_is_found() {
    let s = with_operations(
        r#"permit (principal, action == Action::"update", resource is Seat)
           when { context.operation == "Seat.clear" && principal in resource.hall.clerk };
           permit (principal, action == Action::"update", resource is Seat)
           when { context.operation == "Seat.take" && resource.holder == principal };"#,
    );
    let z3 = Z3::default();
    let fs = Verifier::new(&s, &z3).builtins();
    let id = "builtin.no_self_grant.Seat.holder.update";
    let f = fs.iter().find(|f| f.id == id).expect("asked");
    assert_eq!(f.status, Status::Refuted);
    let cx = f.counterexample.as_ref().expect("an example");
    assert!(cx.replay_agrees && cx.cedar_agrees, "{:#?}", cx.steps);
    let of = |r: &proton_core::eval::Request| r.context.get("operation").cloned();
    assert_eq!(of(&cx.decoded.req).as_deref(), Some("Seat.clear"));
    assert_eq!(of(&cx.decoded.req2).as_deref(), Some("Seat.take"));
}

//! What an app's rules say of its tenants and of who is in them. A field's own
//! rule and that to delete one hold in Atom's tenant API too, and
//! `manage_members` is told what happens and about which role, so that rules can tell them apart. Who starts
//! a tenant gets the role that the app marks, and the last to have it stays.
//! On an app of its own, PostgreSQL and SQLite.

use std::time::Duration;

use atom::db::Database;
use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::common::{app::World, db::query};

/// A tenant keeps its name. Owners do everything to members; admins only to
/// members below them. A member sees the others, and anybody may leave. Any
/// person starts a tenant, and is its owner, who may delete it.
const RULES: &str = r#"
permit (principal is Human, action == Action::"create_tenant", resource is Platform);

forbid (principal, action == Action::"update.name", resource is Tenant);

permit (principal, action == Action::"delete", resource is Tenant)
when { principal in resource.owner };

permit (principal, action == Action::"manage_members", resource is Tenant)
when { principal in resource.owner };

permit (principal, action == Action::"manage_members", resource is Tenant)
when { principal in resource.admin && (context.change == "list_invitations" ||
       ((context.change == "invite" || context.change == "set_roles" || context.change == "remove") &&
        (context.role == "member" || context.role == "directory"))) };

permit (principal, action == Action::"manage_members", resource is Tenant)
when { principal in resource.member && context.change == "list_members" };

permit (principal, action == Action::"manage_members", resource is Tenant)
when { context.change == "leave" };
"#;

const MODELS: &str = "entity Note in [Tenant] { tenant: Tenant, @length(\"1,80\") title: String };";

/// Atom's own project, but with an `owner` over `admin`, never none, and an action that
/// says what happens to a member.
async fn world() -> (World, Database) {
    let one = |text: &str, from: &str, to: &str| {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text.replace(from, to)
    };
    let models = include_str!("../../../atom-app/project/schema/atom.cedarschema");
    let admin = r#"@includes("member, directory") admin: Role,"#;
    let models = one(
        models,
        admin,
        &format!(r#"@creator @keep_one @includes("admin") owner: Role, {admin}"#),
    );
    let action = "  resource: [Tenant],\n};\naction \"manage_credentials\"";
    let told = action.replace("],\n", "],\n  context: { change: String, role: String },\n");
    let models = one(&models, action, &told);
    let rules = include_str!("../../../atom-app/project/schema/atom.cedar");
    let all = r#"permit (principal, action == Action::"manage_members", resource is Tenant)
when { principal in resource.admin };"#;
    let rules = one(rules, all, "");
    let files: [(&str, &str); 2] = [
        ("schema/atom.cedarschema", &models),
        ("schema/atom.cedar", &rules),
    ];
    let db = crate::common::pool_for("Note", MODELS, RULES, "", &files).await;
    // The names of roles that Atom's own migrations let a membership have.
    if matches!(db, Database::Postgres(_)) {
        let names = "ALTER TABLE tenant_memberships
             DROP CONSTRAINT IF EXISTS tenant_memberships_roles_check";
        query(names).execute(&db).await.expect("allow owners");
    }
    (World::start(db.clone()).await, db)
}

/// Somebody who never signs in, in `tenant` with `role` unless that is empty.
async fn somebody(w: &World, db: &Database, tenant: Uuid, role: &str) -> Uuid {
    let id = Uuid::new_v4();
    query("INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')")
        .bind(id)
        .bind(format!("m86-{id}"))
        .execute(db)
        .await
        .expect("somebody");
    if !role.is_empty() {
        w.join(tenant, id, role).await;
    }
    id
}

/// The status of `method path` for the holder of `token`.
async fn status(w: &World, token: &str, method: Method, path: &str, body: Value) -> u16 {
    let body = Some(body).filter(|b| !b.is_null());
    w.send(method, path, token, body).await.0.as_u16()
}

/// What Atom answers `query` of `token`: the data, or the first error's code.
async fn graphql(w: &World, token: &str, query: String) -> Result<Value, Value> {
    let body = Some(json!({ "query": query }));
    let (_, said) = w.send(Method::POST, "/graphql", token, body).await;
    match said["errors"][0]["extensions"]["code"].clone() {
        Value::Null => Ok(said["data"].clone()),
        code => Err(code),
    }
}

#[tokio::test]
#[ignore]
async fn a_tenant_changes_as_the_rules_of_its_fields_say() {
    let (w, db) = world().await;
    let acme = w.tenant("acme").await;
    let (ada, ada_t) = w.person("ada").await;
    w.join(acme, ada, "admin").await;
    let at = format!("/tenants/{acme}");
    let free = |what: &str| format!("{what}-{}", Uuid::new_v4());

    // The alias is anybody's who may update the tenant.
    let (alias, name) = (free("a"), free("b"));
    let change = json!({ "alias": alias });
    let (status, said) = w.send(Method::PATCH, &at, &ada_t, Some(change)).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    for change in [
        json!({ "name": name }),
        json!({ "name": name, "alias": free("c") }),
    ] {
        let (status, said) = w.send(Method::PATCH, &at, &ada_t, Some(change)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
    }
    let rename = format!(
        r#"mutation {{ updateTenant(id: "{acme}", input: {{ name: "{name}" }}) {{ name alias }} }}"#
    );
    let refused = graphql(&w, &ada_t, rename.clone()).await;
    assert_eq!(refused, Err(json!("FORBIDDEN")));

    // Who runs the platform still may, and the refused changes left nothing.
    let (boss, boss_t) = w.person("boss").await;
    crate::common::make_platform_admin(&db, boss).await;
    let renamed = graphql(&w, &boss_t, rename).await.expect("renamed");
    assert_eq!(
        renamed["updateTenant"],
        json!({ "name": name, "alias": alias })
    );
}

#[tokio::test]
#[ignore]
async fn whom_the_rules_let_deletes_a_tenant_and_no_more_than_that() {
    let (w, db) = world().await;
    let (acme, other) = (w.tenant("acme").await, w.tenant("other").await);
    let (owner, owner_t) = w.person("olga").await;
    let (admin, admin_t) = w.person("ada").await;
    for tenant in [acme, other] {
        w.join(tenant, owner, "owner").await;
        w.join(tenant, admin, "admin").await;
    }
    let (_, stranger_t) = w.person("sam").await;
    let at = |tenant: Uuid, what: &str| format!("/tenants/{tenant}{what}");
    let none = || json!({});

    // Not who else is in it, nor a token that was not given this.
    let scopes = json!([{ "model": "Tenant", "action": "read" }]);
    let reads = w.token(&owner_t, scopes).await;
    for token in [&admin_t, &stranger_t, &reads] {
        let refused = status(&w, token, Method::DELETE, &at(acme, ""), none()).await;
        assert_eq!(refused, 403);
    }
    // To pause it, and what comes after, stays with who runs the platform.
    for what in ["/disable", "/freeze", "/purge", "/restore"] {
        let refused = status(&w, &owner_t, Method::POST, &at(acme, what), none()).await;
        assert_eq!(refused, 403, "{what}");
    }

    let gone = status(&w, &owner_t, Method::DELETE, &at(acme, ""), none()).await;
    assert_eq!(gone, 204);
    let delete = format!(r#"mutation {{ deleteTenant(id: "{other}") }}"#);
    let refused = graphql(&w, &admin_t, delete.clone()).await;
    assert_eq!(refused, Err(json!("FORBIDDEN")));
    graphql(&w, &owner_t, delete).await.expect("deleted");

    // They are still signed in, and do not bring it back.
    let (said, mine) = w.send(Method::GET, "/auth/session", &owner_t, None).await;
    assert_eq!(said, StatusCode::OK, "{mine}");
    for tenant in [acme, other] {
        let seen = status(&w, &owner_t, Method::GET, &at(tenant, ""), none()).await;
        assert!(matches!(seen, 403 | 404), "{seen}");
        let back = at(tenant, "/restore");
        let refused = status(&w, &owner_t, Method::POST, &back, none()).await;
        assert_eq!(refused, 403);
    }
    let (boss, boss_t) = w.person("boss").await;
    crate::common::make_platform_admin(&db, boss).await;
    let back = status(&w, &boss_t, Method::POST, &at(acme, "/restore"), none()).await;
    assert_eq!(back, 200);
    // Who runs the platform deletes any.
    let gone = status(&w, &boss_t, Method::DELETE, &at(acme, ""), none()).await;
    assert_eq!(gone, 204);
}

#[tokio::test]
#[ignore]
async fn rules_tell_apart_what_happens_to_which_member() {
    let (w, db) = world().await;
    let acme = w.tenant("acme").await;
    let mut tokens = Vec::new();
    for role in ["owner", "admin", "member"] {
        let (who, token) = w.person(role).await;
        w.join(acme, who, role).await;
        tokens.push(token);
    }
    tokens.push(w.person("outsider").await.1);
    let [owner, admin, member, outsider] = &tokens[..] else {
        unreachable!()
    };
    let at = format!("/tenants/{acme}");
    let none = Value::Null;

    // Who sees what: owner, admin, member, outsider.
    for (path, expected) in [
        (
            format!("/memberships?tenant_id={acme}"),
            [200, 200, 200, 403],
        ),
        (format!("{at}/invitations"), [200, 200, 403, 403]),
        // Whole records of people, and of those who are no members yet.
        (format!("{at}/members"), [200, 403, 403, 403]),
        (
            format!("{at}/assignable-entities?q=some"),
            [200, 403, 403, 403],
        ),
    ] {
        for (token, expected) in tokens.iter().zip(expected) {
            let got = status(&w, token, Method::GET, &path, none.clone()).await;
            assert_eq!(got, expected, "{path}");
        }
    }

    // Changes: of somebody with a role, to others.
    let everybody = [owner, admin, member, outsider];
    for (method, has, body, expected) in [
        (
            Method::PUT,
            "",
            json!({ "roles": ["member"] }),
            [204, 403, 403, 403],
        ),
        (
            Method::PATCH,
            "member",
            json!({ "roles": ["directory"] }),
            [204, 204, 403, 403],
        ),
        (
            Method::PATCH,
            "member",
            json!({ "roles": [] }),
            [204, 204, 403, 403],
        ),
        // What a member has counts as much as what it would get.
        (
            Method::PATCH,
            "member",
            json!({ "roles": ["admin"] }),
            [204, 403, 403, 403],
        ),
        (
            Method::PATCH,
            "member",
            json!({ "roles": ["member", "owner"] }),
            [204, 403, 403, 403],
        ),
        (
            Method::PATCH,
            "admin",
            json!({ "roles": ["member"] }),
            [204, 403, 403, 403],
        ),
        (Method::DELETE, "member", Value::Null, [204, 204, 403, 403]),
        (Method::DELETE, "admin", Value::Null, [204, 403, 403, 403]),
        (Method::DELETE, "owner", Value::Null, [204, 403, 403, 403]),
    ] {
        for (token, expected) in everybody.iter().zip(expected) {
            let who = somebody(&w, &db, acme, has).await;
            let path = format!("{at}/members/{who}");
            let got = status(&w, token, method.clone(), &path, body.clone()).await;
            assert_eq!(got, expected, "{method} {has} {body}");
        }
    }

    // Invitations: by the roles they give, and those of the one they replace.
    let invitations = format!("{at}/invitations");
    let invite = |who: Uuid, roles: Value| json!({ "invitee_user_id": who, "roles": roles });
    for (roles, expected) in [
        (json!(["member"]), [201, 201, 403, 403]),
        (json!(["member", "admin"]), [201, 403, 403, 403]),
        (json!([]), [201, 403, 403, 403]),
    ] {
        for (token, expected) in everybody.iter().zip(expected) {
            let body = invite(somebody(&w, &db, acme, "").await, roles.clone());
            let got = status(&w, token, Method::POST, &invitations, body).await;
            assert_eq!(got, expected, "{roles}");
        }
    }
    let bob = somebody(&w, &db, acme, "").await;
    let mut made = Vec::new();
    for role in ["admin", "member"] {
        let body = Some(invite(bob, json!([role])));
        let (got, invitation) = w.send(Method::POST, &invitations, owner, body).await;
        assert_eq!(got, StatusCode::CREATED, "{invitation}");
        let one = format!("{invitations}/{}", invitation["id"].as_str().unwrap());
        let again = status(
            &w,
            admin,
            Method::POST,
            &invitations,
            invite(bob, json!(["member"])),
        );
        made.push((
            again.await,
            status(&w, admin, Method::DELETE, &one, none.clone()).await,
        ));
    }
    assert_eq!(made, [(403, 403), (201, 204)]);

    // Everybody's own membership is theirs to end, and nobody else's is.
    for role in ["owner", "admin", "member"] {
        let (who, token) = w.person(role).await;
        w.join(acme, who, role).await;
        let path = format!("{at}/members/{who}");
        let scoped = w
            .token(&token, json!([{ "model": "Tenant", "action": "update" }]))
            .await;
        assert_eq!(
            status(&w, &scoped, Method::DELETE, &path, none.clone()).await,
            403
        );
        assert_eq!(
            status(&w, &token, Method::DELETE, &path, none.clone()).await,
            204
        );
    }

    // Nothing in a tenant that is not active.
    let (who, token) = w.person("late").await;
    w.join(acme, who, "member").await;
    query("UPDATE tenants SET status = 'frozen' WHERE id = $1")
        .bind(acme)
        .execute(&db)
        .await
        .expect("freeze");
    let path = format!("{at}/members/{who}");
    for token in [owner, &token] {
        let got = status(&w, token, Method::DELETE, &path, none.clone()).await;
        assert_eq!(got, 403);
    }
}

#[tokio::test]
#[ignore]
async fn memberships_say_who_somebody_is() {
    let (w, _) = world().await;
    let acme = w.tenant("acme").await;
    let (ada, ada_t) = w.person("ada").await;
    w.join(acme, ada, "member").await;
    let path = format!("/memberships?tenant_id={acme}");
    let (_, rest) = w.send(Method::GET, &path, &ada_t, None).await;
    let name = rest["items"][0]["name"].as_str().expect("a name");
    assert!(name.starts_with("ada-"), "{rest}");
    assert_eq!(
        rest["items"],
        json!([{ "tenant_id": acme, "entity_id": ada, "name": name, "kind": "human", "roles": ["member"] }])
    );
    let asked = format!(r#"{{ memberships(tenantId: "{acme}") {{ items {{ name kind }} }} }}"#);
    let said = graphql(&w, &ada_t, asked).await.expect("memberships");
    let items = json!([{ "name": name, "kind": "human" }]);
    assert_eq!(said["memberships"]["items"], items);
}

/// A change waits for the one before it, and goes by what that one left.
#[tokio::test]
#[ignore]
async fn an_admin_who_is_demoted_meanwhile_changes_nobody() {
    let (w, db) = world().await;
    let acme = w.tenant("acme").await;
    let (bob, bob_t) = w.person("bob").await;
    let (cyd, _) = w.person("cyd").await;
    w.join(acme, bob, "admin").await;
    w.join(acme, cyd, "member").await;

    let mut demotion = db.begin().await.expect("transaction");
    atom::tenants::repo::lock_active_tenant(&mut demotion, acme)
        .await
        .expect("lock");
    query("UPDATE tenant_memberships SET roles = ARRAY['member'] WHERE principal_id = $1")
        .on_sqlite(
            "UPDATE tenant_memberships SET roles = json_array('member') WHERE principal_id = $1",
        )
        .bind(bob)
        .execute(&mut demotion)
        .await
        .expect("demote bob");
    let path = format!("/tenants/{acme}/members/{cyd}");
    let removal = w.send(Method::DELETE, &path, &bob_t, None);
    let commit = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        demotion.commit().await.expect("commit");
    };
    let ((status, said), ()) = tokio::join!(removal, commit);
    assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
}

#[tokio::test]
#[ignore]
async fn a_tenant_never_loses_its_last_owner() {
    let (w, db) = world().await;
    let (ada, ada_t) = w.person("ada").await;
    let name = format!("acme-{}", Uuid::new_v4());
    let body = Some(json!({ "name": name }));
    let (made, tenant) = w.send(Method::POST, "/tenants", &ada_t, body).await;
    assert_eq!(made, StatusCode::CREATED, "{tenant}");
    let acme: Uuid = tenant["id"].as_str().unwrap().parse().unwrap();
    let at = format!("/tenants/{acme}");
    let none = Value::Null;
    let roles = async |token: &str| {
        let mine = format!("{at}/my-roles");
        w.send(Method::GET, &mine, token, None).await.1["roles"].clone()
    };
    assert_eq!(roles(&ada_t).await, json!(["owner"]));

    // An invitation to a lower role would take it too.
    let invitation = Some(json!({ "invitee_user_id": ada, "roles": ["member"] }));
    let invitations = format!("{at}/invitations");
    let (invited, said) = w.send(Method::POST, &invitations, &ada_t, invitation).await;
    assert_eq!(invited, StatusCode::CREATED, "{said}");
    let own = format!("{at}/members/{ada}");
    let accept = format!("{invitations}/accept");
    let lower = json!({ "roles": ["admin"] });
    let ways = [
        (Method::DELETE, own.as_str(), &none),
        (Method::PATCH, own.as_str(), &lower),
        (Method::PUT, own.as_str(), &lower),
        (Method::POST, accept.as_str(), &none),
    ];
    let refused = async || {
        for (method, path, body) in &ways {
            let got = status(&w, &ada_t, method.clone(), path, (*body).clone()).await;
            assert_eq!(got, 409, "{method} {path}");
        }
        assert_eq!(roles(&ada_t).await, json!(["owner"]));
    };
    refused().await;
    let leave =
        format!(r#"mutation {{ removeTenantMember(tenantId: "{acme}", entityId: "{ada}") }}"#);
    assert_eq!(graphql(&w, &ada_t, leave).await, Err(json!("CONFLICT")));

    // An owner who cannot act does not count, nor does an admin.
    let (bob, bob_t) = w.person("bob").await;
    w.join(acme, bob, "owner").await;
    somebody(&w, &db, acme, "admin").await;
    let make = |state: &str| {
        query(&format!(
            "UPDATE entities SET status = '{state}' WHERE id = $1"
        ))
        .bind(bob)
    };
    make("suspended").execute(&db).await.expect("suspend bob");
    refused().await;
    make("active").execute(&db).await.expect("wake bob");

    // What the role is not about goes on, and with another owner so does this.
    let (cyd, cyd_t) = w.person("cyd").await;
    w.join(acme, cyd, "member").await;
    let leave = |who: Uuid| format!("{at}/members/{who}");
    assert_eq!(
        status(&w, &cyd_t, Method::DELETE, &leave(cyd), none.clone()).await,
        204
    );
    assert_eq!(
        status(&w, &ada_t, Method::DELETE, &own, none.clone()).await,
        204
    );
    assert_eq!(
        status(&w, &bob_t, Method::DELETE, &leave(bob), none.clone()).await,
        409
    );

    // A tenant that has none is not held up.
    let (dan, dan_t) = w.person("dan").await;
    let old = w.tenant("old").await;
    w.join(old, dan, "admin").await;
    let path = format!("/tenants/{old}/members/{dan}");
    assert_eq!(status(&w, &dan_t, Method::DELETE, &path, none).await, 204);
}

#[tokio::test]
#[ignore]
async fn of_two_owners_who_leave_at_once_one_stays() {
    let (w, _) = world().await;
    let (ada, ada_t) = w.person("ada").await;
    let (bob, bob_t) = w.person("bob").await;
    for _ in 0..10 {
        let acme = w.tenant("acme").await;
        w.join(acme, ada, "owner").await;
        w.join(acme, bob, "owner").await;
        let (a, b) = (
            format!("/tenants/{acme}/members/{ada}"),
            format!("/tenants/{acme}/members/{bob}"),
        );
        let (a, b) = tokio::join!(
            status(&w, &ada_t, Method::DELETE, &a, Value::Null),
            status(&w, &bob_t, Method::DELETE, &b, Value::Null),
        );
        assert_eq!([a.min(b), a.max(b)], [204, 409]);
    }
}

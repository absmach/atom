//! What a list's search finds in an app's `@search` fields, the same on
//! PostgreSQL and SQLite: any part of a word, in any case of any alphabet,
//! only in text that is marked and open.

use uuid::Uuid;

use crate::common::db::{query, query_shared};

fn app() -> atom_app::App {
    let dir = std::env::temp_dir().join(format!("atom-m70-{}", Uuid::new_v4()));
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../atom-app/project");
    std::fs::create_dir_all(dir.join("schema")).expect("project folder");
    for f in [
        "proton.toml",
        "schema/atom.cedarschema",
        "schema/atom.cedar",
    ] {
        std::fs::copy(project.join(f), dir.join(f)).expect(f);
    }
    std::fs::write(
        dir.join("schema/pages.cedarschema"),
        r#"entity Page in [Tenant] {
             tenant: Tenant, @search title: String,
             @search("unless sealed") body?: String, sealed: Bool, remark: String,
           };
           entity Stamp in [Tenant] { tenant: Tenant, text: String };"#,
    )
    .expect("schema");
    std::fs::write(
        dir.join("schema/pages.cedar"),
        r#"permit (principal, action == Action::"read", resource is Page) when { principal in resource.tenant.member };
           permit (principal, action == Action::"read", resource is Stamp) when { principal in resource.tenant.member };"#,
    )
    .expect("rules");
    let app = atom_app::App::load(&dir).unwrap_or_else(|e| panic!("{e}"));
    std::fs::remove_dir_all(&dir).expect("remove project folder");
    app
}

#[tokio::test]
#[ignore]
async fn a_search_finds_marked_text_in_any_case() {
    let db = crate::common::pool().await;
    let app = app();
    query_shared("DROP TABLE IF EXISTS page")
        .execute(&db)
        .await
        .expect("drop");
    for statement in (app.ddl(db.kind()).split(";\n"))
        .filter(|s| s.contains("\"page\"") || s.contains("CREATE EXTENSION"))
    {
        query_shared(statement)
            .execute(&db)
            .await
            .unwrap_or_else(|e| panic!("{e}: {statement}"));
    }
    let (acme, ada) = (Uuid::new_v4(), Uuid::new_v4());
    let tenant = "INSERT INTO tenants (id, name) VALUES ($1, $2)";
    let who = "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')";
    for (sql, id) in [(tenant, acme), (who, ada)] {
        query(sql, sql)
            .bind(id)
            .bind(format!("m70-{id}"))
            .execute(&db)
            .await
            .expect("a tenant and a member");
    }
    query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, ARRAY['member'])",
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, json_array('member'))",
    )
    .bind(acme)
    .bind(ada)
    .execute(&db)
    .await
    .expect("a member");
    for (title, body, sealed) in [
        ("Šljiva i ΑΒΓ", Some("50% off (a.b) c:\\d"), false),
        ("Invoice", Some("Q0lQSEVS Voice"), true),
        ("Plain", None, false),
    ] {
        let sql = "INSERT INTO page (id, tenant_id, title, body, sealed, remark) VALUES ($1, $2, $3, $4, $5, 'hidden')";
        query(sql, sql)
            .bind(Uuid::new_v4())
            .bind(acme)
            .bind(title)
            .bind(body)
            .bind(sealed)
            .execute(&db)
            .await
            .expect(title);
    }
    let ask = |model: &str, words: &str| {
        serde_json::from_value(serde_json::json!({
            "model": model, "search": words,
            "sort": { "field": if model == "Page" { "title" } else { "id" } },
        }))
        .expect("a list")
    };
    for (words, expected) in [
        ("šLJIV", vec!["Šljiva i ΑΒΓ"]),
        ("αβγ", vec!["Šljiva i ΑΒΓ"]),
        ("voic", vec!["Invoice"]),
        ("i", vec!["Invoice", "Plain", "Šljiva i ΑΒΓ"]),
        // Two words, each in a field of its own.
        ("ljiva OFF", vec!["Šljiva i ΑΒΓ"]),
        // Every sign stands for itself.
        ("50%", vec!["Šljiva i ΑΒΓ"]),
        ("(A.B)", vec!["Šljiva i ΑΒΓ"]),
        ("c:\\d", vec!["Šljiva i ΑΒΓ"]),
        ("a_b", vec![]),
        ("in.oice", vec![]),
        // A sealed text, and one that is not marked.
        ("q0lq", vec![]),
        ("hidden", vec![]),
    ] {
        let rows = (app.list(&db, ada, Some(acme), &ask("Page", words)).await)
            .unwrap_or_else(|e| panic!("{words}: {e}"));
        let mut found: Vec<_> = rows.iter().filter_map(|r| r["title"].as_str()).collect();
        // The databases order letters in their own ways.
        found.sort_unstable();
        assert_eq!(found, expected, "{words}");
    }
    let refused = (app.list(&db, ada, Some(acme), &ask("Stamp", "x")).await)
        .expect_err("nothing to search")
        .to_string();
    assert!(refused.contains("@search"), "{refused}");
}

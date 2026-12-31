//! What a list's search finds in an app's `@search` fields, the same on
//! PostgreSQL and SQLite: any part of a word, in any case of any alphabet,
//! only in text that is marked and open.

use uuid::Uuid;

use crate::common::db::query;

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
           entity Stamp in [Tenant] { tenant: Tenant, text: String };
           entity Topic in [Tenant] { tenant: Tenant, @search name: String };
           @search("topic.name")
           entity Story in [Tenant] { tenant: Tenant, topic: Topic, @search title: String };"#,
    )
    .expect("schema");
    std::fs::write(
        dir.join("schema/pages.cedar"),
        r#"permit (principal, action == Action::"read", resource is Page) when { principal in resource.tenant.member };
           permit (principal, action == Action::"read", resource is Stamp) when { principal in resource.tenant.member };
           permit (principal, action == Action::"read", resource is Topic) when { principal in resource.tenant.member };
           permit (principal, action == Action::"read", resource is Story) when { principal in resource.tenant.member };"#,
    )
    .expect("rules");
    let app = atom_app::App::load(&dir).unwrap_or_else(|e| panic!("{e}"));
    std::fs::remove_dir_all(&dir).expect("remove project folder");
    app
}

/// The tables of `models`, new and empty.
async fn tables(db: &atom::db::Database, app: &atom_app::App, models: &[&str]) {
    for model in models.iter().rev() {
        let sql = format!("DROP TABLE IF EXISTS {model}");
        query(&sql).execute(db).await.expect("drop");
    }
    for statement in app.ddl(db.kind()).split(";\n").filter(|s| {
        s.contains("CREATE EXTENSION") || models.iter().any(|m| s.contains(&format!(" \"{m}\"")))
    }) {
        query(statement)
            .execute(db)
            .await
            .unwrap_or_else(|e| panic!("{e}: {statement}"));
    }
}

/// A tenant, and a member of it.
async fn member(db: &atom::db::Database) -> (Uuid, Uuid) {
    let (acme, ada) = (Uuid::new_v4(), Uuid::new_v4());
    let tenant = "INSERT INTO tenants (id, name) VALUES ($1, $2)";
    let who = "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')";
    for (sql, id) in [(tenant, acme), (who, ada)] {
        query(sql)
            .bind(id)
            .bind(format!("m70-{id}"))
            .execute(db)
            .await
            .expect("a tenant and a member");
    }
    query("INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, ARRAY['member'])").on_sqlite("INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, json_array('member'))")
    .bind(acme)
    .bind(ada)
    .execute(db)
    .await
    .expect("a member");
    (acme, ada)
}

/// Few records found through related ones and many are looked for in two
/// ways on PostgreSQL (1,000 is where they part): both find all of them, on
/// every page and in the total.
#[tokio::test]
#[ignore]
async fn a_search_finds_records_by_related_ones() {
    let db = crate::common::pool().await;
    let app = app();
    tables(&db, &app, &["topic", "story"]).await;
    let (acme, ada) = member(&db).await;
    let mut stories = 0;
    for (name, count) in [("Quiet", 3), ("Crowded", 1200)] {
        let topic = Uuid::new_v4();
        let sql = "INSERT INTO topic (id, tenant_id, name) VALUES ($1, $2, $3)";
        query(sql)
            .bind(topic)
            .bind(acme)
            .bind(name)
            .execute(&db)
            .await
            .expect(name);
        for n in 0..count {
            stories += 1;
            let sql = "INSERT INTO story (id, tenant_id, topic_id, title) VALUES ($1, $2, $3, $4)";
            query(sql)
                .bind(Uuid::from_u128(stories))
                .bind(acme)
                .bind(topic)
                .bind(format!("Story {n}."))
                .execute(&db)
                .await
                .expect("a story");
        }
    }
    for (words, expected) in [
        ("quiet", 3),
        ("crowded", 1200),
        ("rowd", 1200),
        // Too short for an index.
        ("ow", 1200),
        // Each word in its own place.
        ("crowded 1199.", 1),
        ("quiet 1199.", 0),
        ("quiet crowded", 0),
        ("story", 1203),
        ("nowhere", 0),
    ] {
        let mut found = std::collections::BTreeSet::new();
        let mut after = serde_json::Value::Null;
        loop {
            let q = serde_json::from_value(serde_json::json!({
                "model": "Story", "search": words, "limit": 100, "after": after,
            }))
            .expect("a list");
            let beside = atom_app::Beside {
                total: true,
                ..Default::default()
            };
            let page = (app.page(&db, ada.into(), Some(acme), &q, beside).await)
                .unwrap_or_else(|e| panic!("{words}: {e}"));
            assert_eq!(page.total, Some(expected as i64), "{words}");
            let ids: Vec<String> = (page.items.iter())
                .map(|r| r["id"].as_str().expect("an id").to_string())
                .collect();
            assert!(ids.is_sorted(), "{words}");
            found.extend(ids.iter().cloned());
            match ids.last() {
                Some(id) if ids.len() == 100 => after = serde_json::json!({ "id": id }),
                _ => break,
            }
        }
        assert_eq!(found.len(), expected, "{words}");
    }
}

#[tokio::test]
#[ignore]
async fn a_search_finds_marked_text_in_any_case() {
    let db = crate::common::pool().await;
    let app = app();
    tables(&db, &app, &["page"]).await;
    let (acme, ada) = member(&db).await;
    for (title, body, sealed) in [
        ("Šljiva i ΑΒΓ", Some("50% off (a.b) c:\\d"), false),
        ("Invoice", Some("Q0lQSEVS Voice"), true),
        ("Plain", None, false),
    ] {
        let sql = "INSERT INTO page (id, tenant_id, title, body, sealed, remark) VALUES ($1, $2, $3, $4, $5, 'hidden')";
        query(sql)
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

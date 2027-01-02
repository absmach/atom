//! Records in every shape of access, for the load tool and for the test that
//! counts statements.

use atom::db::{on_pool, Database};
use atom_app::operations::{Context, Fault, Input, Operations};
use serde_json::json;
use sqlx::QueryBuilder;
use uuid::Uuid;

pub const MODELS: &str = include_str!("load.cedarschema");
pub const RULES: &str = include_str!("load.cedar");
pub const SETTINGS: &str = include_str!("proton.toml");
/// Files of the project beside its models and rules.
pub const FILES: &[(&str, &str)] = &[("operations/load.ts", include_str!("operations/load.ts"))];

/// People who own the notes: each owns one of `OWNERS`.
const OWNERS: usize = 100;
/// Documents shared with the member directly, and with each of its teams.
const SHARED: usize = 40;
const TEAMS: usize = 3;
/// Folders under one another, and how many such chains there are.
const DEEP: usize = 8;

/// What a request can name.
pub struct World {
    pub member: Uuid,
    pub tenant: Uuid,
    /// A tenant a ten-thousandth of the size, with at least ten tickets.
    pub small: Uuid,
    pub notes: Vec<Uuid>,
    pub shared: Vec<Uuid>,
    pub hidden: Vec<Uuid>,
    pub tickets: Vec<Uuid>,
    pub stock: Uuid,
}

/// Inserts `$rows`, a few hundred to a statement, on either database.
macro_rules! insert {
    ($db:expr, $into:expr, $rows:expr, |$bind:ident, $row:ident| $push:expr) => {
        for rows in $rows.chunks(500) {
            on_pool!($db, |conn| {
                let mut query = QueryBuilder::new(concat!("INSERT INTO ", $into, " "));
                query.push_values(rows, |mut $bind, $row| {
                    $push;
                });
                query.build().execute(conn).await.map(drop)
            })
            .expect($into)
        }
    };
}

fn ids(n: usize) -> Vec<Uuid> {
    (0..n).map(|_| Uuid::new_v4()).collect()
}

/// Fills an empty database with `records` of each large model. `member` has a
/// few of them, `admin` is an admin of both tenants.
pub async fn fill(db: &Database, member: Uuid, admin: Uuid, records: usize) -> World {
    let (tenant, small) = (Uuid::new_v4(), Uuid::new_v4());
    insert!(
        db,
        "tenants (id, name)",
        [(tenant, "Large"), (small, "Small")],
        |b, t| { b.push_bind(t.0).push_bind(t.1) }
    );
    for (person, tenant, role) in [
        (member, tenant, "member"),
        (admin, tenant, "admin"),
        (admin, small, "admin"),
    ] {
        atom::db::on_db!(db, |conn| sqlx::query(if db.kind().as_str() == "sqlite" {
            "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles, status)
             VALUES ($1, 'human', $2, json_array($3), 'active')"
        } else {
            "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles, status)
             VALUES ($1, 'human', $2, ARRAY[$3], 'active')"
        })
        .bind(tenant)
        .bind(person)
        .bind(role)
        .execute(conn)
        .await
        .map(drop))
        .expect("membership");
    }

    let mut owners = ids(OWNERS);
    owners[0] = member;
    insert!(db, "principals (id, kind)", owners[1..], |b, id| {
        b.push_bind(*id).push_bind("human")
    });
    insert!(db, "human (id, name, tenant_id)", owners[1..], |b, id| {
        b.push_bind(*id).push_bind(id.to_string()).push_bind(tenant)
    });

    let title = |i: usize| format!("number {i} of many");
    let notes: Vec<_> = ids(records).into_iter().enumerate().collect();
    insert!(
        db,
        "note (id, tenant_id, owner_id, title, made)",
        notes,
        |b, n| {
            b.push_bind(n.1)
                .push_bind(tenant)
                .push_bind(owners[n.0 % OWNERS])
                .push_bind(title(n.0))
                .push_bind(n.0 as i64)
        }
    );

    let documents: Vec<_> = ids(records).into_iter().enumerate().collect();
    insert!(
        db,
        "document (id, tenant_id, title, made)",
        documents,
        |b, d| {
            b.push_bind(d.1)
                .push_bind(tenant)
                .push_bind(title(d.0))
                .push_bind(d.0 as i64)
        }
    );
    let teams = ids(TEAMS);
    insert!(db, "team (id, tenant_id, name)", teams, |b, id| {
        b.push_bind(*id).push_bind(tenant).push_bind("team")
    });
    insert!(
        db,
        "human_teams (tenant_id, human_id, team_id)",
        teams,
        |b, id| { b.push_bind(tenant).push_bind(member).push_bind(*id) }
    );
    // Spread over the whole table, some of them shared twice.
    let apart = (records / (SHARED * (TEAMS + 1))).max(1);
    let mut grants = Vec::new();
    for (i, (_, id)) in documents.iter().step_by(apart).enumerate() {
        match i % (TEAMS + 1) {
            0 => grants.push(("human", member, *id)),
            team => grants.push(("team", teams[team - 1], *id)),
        }
        if i % 10 == 1 {
            grants.push(("human", member, *id));
        }
    }
    let shared: Vec<Uuid> = documents.iter().step_by(apart).map(|d| d.1).collect();
    let seen: std::collections::HashSet<_> = shared.iter().collect();
    let hidden: Vec<Uuid> = (documents.iter().map(|d| d.1))
        .filter(|id| !seen.contains(id))
        .take(1000)
        .collect();

    let chains: Vec<Vec<Uuid>> = (0..(records / 200).max(4)).map(|_| ids(DEEP)).collect();
    let mut folders = Vec::new();
    for level in 0..DEEP {
        folders.extend(
            chains
                .iter()
                .map(|chain| (chain[level], level.checked_sub(1).map(|above| chain[above]))),
        );
    }
    insert!(
        db,
        "folder (id, tenant_id, name, parent_id)",
        folders,
        |b, f| {
            b.push_bind(f.0)
                .push_bind(tenant)
                .push_bind("folder")
                .push_bind(f.1)
        }
    );
    let pages: Vec<_> = ids(records).into_iter().enumerate().collect();
    insert!(
        db,
        "page (id, tenant_id, folder_id, title, made)",
        pages,
        |b, p| {
            b.push_bind(p.1)
                .push_bind(tenant)
                .push_bind(folders[p.0 % folders.len()].0)
                .push_bind(title(p.0))
                .push_bind(p.0 as i64)
        }
    );

    let mut insert_grants = Vec::new();
    for (kind, to, on) in grants {
        insert_grants.push(("document_viewer", kind, to, "Document", on));
    }
    // The top of one chain, the middle and the end of two others.
    for (chain, level) in [(0, 0), (1, DEEP / 2), (2, DEEP - 1)] {
        insert_grants.push((
            "folder_viewer",
            "human",
            member,
            "Folder",
            chains[chain][level],
        ));
    }
    let (people, groups): (Vec<_>, Vec<_>) =
        insert_grants.into_iter().partition(|g| g.1 == "human");
    insert!(
        db,
        r#"grants (tenant_id, "grant", principal_kind, principal_id, resource_type, resource_id)"#,
        people,
        |b, g| {
            b.push_bind(tenant)
                .push_bind(g.0)
                .push_bind(g.1)
                .push_bind(g.2)
                .push_bind(g.3)
                .push_bind(g.4)
        }
    );
    insert!(
        db,
        r#"grants (tenant_id, "grant", group_type, group_id, resource_type, resource_id)"#,
        groups,
        |b, g| {
            b.push_bind(tenant)
                .push_bind(g.0)
                .push_bind("Team")
                .push_bind(g.2)
                .push_bind(g.3)
                .push_bind(g.4)
        }
    );

    let few = (records / 10_000).max(10);
    let tickets: Vec<_> = ids(records + few).into_iter().enumerate().collect();
    insert!(
        db,
        "ticket (id, tenant_id, title, state, made)",
        tickets,
        |b, t| {
            b.push_bind(t.1)
                .push_bind(if t.0 < records { tenant } else { small })
                .push_bind(title(t.0))
                .push_bind(if t.0 % 3 == 0 { "open" } else { "closed" })
                .push_bind(t.0 as i64)
        }
    );
    let stock = Uuid::new_v4();
    insert!(
        db,
        r#"stock (id, tenant_id, name, "left")"#,
        [stock],
        |b, id| {
            b.push_bind(*id)
                .push_bind(tenant)
                .push_bind("chairs")
                .push_bind(1_000_000_i64)
        }
    );
    on_pool!(db, |conn| sqlx::query("ANALYZE")
        .execute(conn)
        .await
        .map(drop))
    .expect("analyze");

    World {
        member,
        tenant,
        small,
        notes: (notes.iter().step_by(OWNERS)).map(|n| n.1).collect(),
        shared,
        hidden,
        tickets: tickets[..records.min(1000)].iter().map(|t| t.1).collect(),
        stock,
    }
}

/// Change a note, and keep what it was as another.
async fn renew(ctx: &Context, input: &Input) -> Result<Uuid, Fault> {
    let note = ctx.get("Note", ctx.target()).await?;
    ctx.update(
        "Note",
        ctx.target(),
        &json!({ "title": input["title"] }),
        None,
    )
    .await?;
    let values =
        json!({ "title": note.text("title")?, "made": note.int("made")?, "owner": ctx.caller() });
    ctx.create("Note", &values).await
}

/// The operations of the project, those of Rust and the scripts. Each pair does
/// the same: reads a record, changes it, and creates a note.
pub async fn operations() -> Operations {
    let code = Operations::new()
        .operation("Note.renew", |ctx: Context, input: Input| async move {
            renew(&ctx, &input).await
        })
        .operation(
            "Note.renew_later",
            |ctx: Context, input: Input| async move {
                let made = renew(&ctx, &input).await?;
                ctx.enqueue("stamp", ctx.target()).await?;
                Ok(made)
            },
        )
        .operation("Note.stamp", |ctx: Context, _: Input| async move {
            let note = ctx.get("Note", ctx.target()).await?;
            let change = json!({ "made": note.int("made")? + 1 });
            ctx.update("Note", ctx.target(), &change, None).await?;
            Ok(ctx.target())
        })
        .operation("Note.break", |ctx: Context, _: Input| async move {
            ctx.get("Note", ctx.target()).await?;
            Err::<Uuid, _>(Fault::broken("a mistake in the code"))
        })
        .operation("Ticket.mark", |ctx: Context, _: Input| async move {
            let change = json!({ "title": "marked" });
            ctx.update("Ticket", ctx.target(), &change, None).await?;
            Ok(ctx.target())
        })
        .operation("Tenant.fan", |ctx: Context, _: Input| async move {
            // `Ticket.create` starts a job on each.
            for _ in 0..100 {
                let values = json!({ "title": "fan", "made": ctx.now() });
                ctx.create("Ticket", &values).await?;
            }
            Ok(ctx.target())
        })
        .operation("Tenant.sweep", |ctx: Context, _: Input| async move {
            Ok(ctx.target())
        })
        .operation("Stock.put", |ctx: Context, _: Input| async move {
            let stock = ctx.get("Stock", ctx.target()).await?;
            ctx.update(
                "Stock",
                ctx.target(),
                &json!({ "left": { "add": 1 } }),
                None,
            )
            .await?;
            let values = json!({ "title": stock.text("name")?, "made": 0, "owner": ctx.caller() });
            ctx.create("Note", &values).await
        })
        .operation("Stock.look", |ctx: Context, input: Input| async move {
            let closed =
                json!({ "filters": [{ "field": "state", "op": "eq", "value": "closed" }] });
            match input["how"].as_str() {
                Some("exists") => ctx.exists("Ticket", &closed).await.map(i64::from),
                Some("count") => ctx.count("Ticket", &closed).await,
                how => Err(Fault::broken(format!("no way to look: {how:?}"))),
            }
        });
    let keep = |model: &'static str, title: &'static str| {
        move |ctx: Context, _: Input| async move {
            ctx.hold(model, ctx.target()).await?;
            let held = ctx.get(model, ctx.target()).await?;
            let values = json!({ "title": held.text(title)?, "made": 0, "owner": ctx.caller() });
            ctx.create("Note", &values).await
        }
    };
    let code = code
        .operation("Note.keep", keep("Note", "title"))
        .operation("Stock.keep", keep("Stock", "name"));
    let app = atom_app::atom_project().expect("the app");
    let code = atom_js::with_scripts(app, code).await.expect("scripts");
    code.check(app).expect("the operations of the app");
    code
}

/// The body of a request, the `n`th of its kind.
type Body = dyn Fn(&World, usize) -> serde_json::Value + Send + Sync;

/// One operation as a client asks for it.
pub struct Ask {
    pub name: &'static str,
    /// By the admin; else by the member.
    pub admin: bool,
    pub path: &'static str,
    pub body: Box<Body>,
    pub status: u16,
}

/// The cases, by the shape they stand for.
pub fn asks() -> Vec<Ask> {
    use serde_json::Value;
    fn ask(
        name: &'static str,
        path: &'static str,
        body: impl Fn(&World, usize) -> Value + Send + Sync + 'static,
    ) -> Ask {
        Ask {
            name,
            admin: false,
            path,
            body: Box::new(body),
            status: 200,
        }
    }
    let list = |model: &'static str, total: bool| {
        move |w: &World, _: usize| {
            json!({ "tenant_id": w.tenant, "model": model, "limit": 20, "total": total,
                    "sort": { "field": "made", "desc": true } })
        }
    };
    let pick = |from: &[Uuid], n: usize| from[n % from.len()];
    let renew = |operation: &'static str| {
        move |w: &World, n: usize| {
            json!({ "tenant_id": w.tenant, "operation": operation, "id": pick(&w.notes, n),
                    "input": { "title": format!("changed {n}") } })
        }
    };
    let look = |name: &'static str, how: &'static str| Ask {
        admin: true,
        ..ask(
            name,
            "/app/execute",
            move |w, _| json!({ "tenant_id": w.tenant, "operation": "Stock.look", "id": w.stock, "input": { "how": how } }),
        )
    };
    let check = |id: Uuid, w: &World| json!({ "tenant_id": w.tenant, "model": "Document", "id": id, "action": "read" });
    vec![
        ask("owned: a page", "/app/list", list("Note", false)),
        ask(
            "owned: a search",
            "/app/list",
            |w, _| json!({ "tenant_id": w.tenant, "model": "Note", "limit": 20, "search": "number 1" }),
        ),
        // With what the buttons of each row need.
        ask("owned: a page and actions", "/app/list", |w, _| {
            json!({ "tenant_id": w.tenant, "model": "Note", "limit": 20,
                    "sort": { "field": "made", "desc": true }, "actions": ["update", "delete"] })
        }),
        ask("shared: a page", "/app/list", list("Document", false)),
        ask(
            "shared: a page and total",
            "/app/list",
            list("Document", true),
        ),
        ask("nested: a page", "/app/list", list("Page", false)),
        Ask {
            admin: true,
            ..ask("broad: a page", "/app/list", list("Ticket", false))
        },
        Ask {
            admin: true,
            ..ask("broad: a page and total", "/app/list", list("Ticket", true))
        },
        Ask {
            admin: true,
            ..ask("uneven: a small tenant", "/app/list", |w, _| {
                json!({ "tenant_id": w.small, "model": "Ticket", "limit": 20, "total": true,
                        "sort": { "field": "made", "desc": true } })
            })
        },
        ask(
            "owned: a summary",
            "/app/summary",
            |w, _| json!({ "tenant_id": w.tenant, "model": "Note", "min": ["made"], "max": ["made"] }),
        ),
        Ask {
            admin: true,
            ..ask(
                "broad: a summary",
                "/app/summary",
                |w, _| json!({ "tenant_id": w.tenant, "model": "Ticket", "by": ["state"], "max": ["made"] }),
            )
        },
        ask(
            "one record",
            "/app/get",
            move |w, n| json!({ "tenant_id": w.tenant, "model": "Document", "id": pick(&w.shared, n) }),
        ),
        // The same as above, with the fields that the models have.
        ask("GraphQL: owned, a page", "/app/graphql", |w, _| {
            json!({ "variables": { "t": w.tenant }, "query": "query($t: ID) {
                notes(tenantId: $t, first: 20, sort: { field: made, desc: true }) {
                  nodes { id title made ownerId } next } }" })
        }),
        Ask {
            admin: true,
            ..ask("GraphQL: broad, and total", "/app/graphql", |w, _| {
                json!({ "variables": { "t": w.tenant }, "query": "query($t: ID) {
                    tickets(tenantId: $t, first: 20, sort: { field: made, desc: true }) {
                      nodes { id title state made } next total } }" })
            })
        },
        ask("GraphQL: one record", "/app/graphql", move |w, n| {
            json!({ "variables": { "t": w.tenant, "id": pick(&w.shared, n) }, "query": "query($t: ID, $id: ID!) {
                document(tenantId: $t, id: $id) { id title made } }" })
        }),
        ask("decision: allowed", "/app/check", move |w, n| {
            check(pick(&w.shared, n), w)
        }),
        ask("decision: denied", "/app/check", move |w, n| {
            check(pick(&w.hidden, n), w)
        }),
        Ask {
            status: 201,
            ..ask("create", "/app/create", |w, n| {
                json!({ "tenant_id": w.tenant, "model": "Note",
                        "values": { "title": format!("made {n}"), "made": n, "owner": w.member } })
            })
        },
        ask("update: apart", "/app/update", move |w, n| {
            json!({ "tenant_id": w.tenant, "model": "Note", "id": pick(&w.notes, n),
                    "values": { "title": format!("changed {n}") } })
        }),
        Ask {
            admin: true,
            ..ask("update: broad", "/app/update", move |w, n| {
                json!({ "tenant_id": w.tenant, "model": "Ticket", "id": pick(&w.tickets, n),
                        "values": { "title": format!("changed {n}") } })
            })
        },
        ask("contended: one record", "/app/update", |w, n| {
            json!({ "tenant_id": w.tenant, "model": "Stock", "id": w.stock,
                    "values": { "left": n } })
        }),
        // Several writes at once, and the same with a read before them: as the
        // caller sends them, as a function of Rust, as a script.
        ask("writes: apart", "/app/write", move |w, n| {
            let note = json!({ "title": "renewed", "made": n, "owner": w.member });
            json!({ "tenant_id": w.tenant, "writes": [
                { "op": "update", "model": "Note", "id": pick(&w.notes, n), "values": { "title": format!("changed {n}") } },
                { "op": "create", "model": "Note", "values": note } ] })
        }),
        ask("operation: Rust", "/app/execute", renew("Note.renew")),
        ask(
            "operation: script",
            "/app/execute",
            renew("Note.renew_script"),
        ),
        ask(
            "operation: starts a job",
            "/app/execute",
            renew("Note.renew_later"),
        ),
        look("operation: exists", "exists"),
        look("operation: count", "count"),
        ask("writes: one record", "/app/write", |w, _| {
            let note = json!({ "title": "chairs", "made": 0, "owner": w.member });
            json!({ "tenant_id": w.tenant, "writes": [
                { "op": "update", "model": "Stock", "id": w.stock, "values": { "left": { "add": 1 } } },
                { "op": "create", "model": "Note", "values": note } ] })
        }),
        ask(
            "Rust: one record",
            "/app/execute",
            |w, _| json!({ "tenant_id": w.tenant, "operation": "Stock.put", "id": w.stock }),
        ),
        ask(
            "Rust: hold, apart",
            "/app/execute",
            move |w, n| json!({ "tenant_id": w.tenant, "operation": "Note.keep", "id": pick(&w.notes, n) }),
        ),
        ask(
            "Rust: hold, one record",
            "/app/execute",
            |w, _| json!({ "tenant_id": w.tenant, "operation": "Stock.keep", "id": w.stock }),
        ),
        ask(
            "script: one record",
            "/app/execute",
            |w, _| json!({ "tenant_id": w.tenant, "operation": "Stock.put_script", "id": w.stock }),
        ),
    ]
}

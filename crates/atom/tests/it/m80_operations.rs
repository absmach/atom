//! An app's named operations, as functions of Rust registered with Atom. What
//! must hold of them is in `common::operations`. On PostgreSQL and SQLite.

use atom_app::operations::{Context, Fault, Operations};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::common::{
    app::World,
    operations::{self as shared, Shop},
};

#[derive(Deserialize)]
struct Reserve {
    quantity: i64,
    note: Option<String>,
}

#[derive(Serialize)]
struct Reserved {
    reservation: Uuid,
    remaining: i64,
    note: Option<String>,
}

async fn reserve(ctx: Context, input: Reserve) -> Result<Reserved, Fault> {
    if input.quantity <= 0 {
        return Err(Fault::invalid("quantity must be more than 0"));
    }
    let item = ctx.get("Item", ctx.target()).await?;
    let total = item.int("price")?.checked_mul(input.quantity);
    let total = total.ok_or_else(|| Fault::invalid("the total is too large"))?;
    let take = json!({ "stock": { "add": -input.quantity } });
    ctx.update("Item", ctx.target(), take, item.revision())
        .await?;
    let made = json!({
        "item": ctx.target(), "owner": ctx.caller(), "quantity": input.quantity,
        "total": total, "note": input.note,
    });
    Ok(Reserved {
        reservation: ctx.create("Reservation", made).await?,
        remaining: item.int("stock")? - input.quantity,
        note: input.note,
    })
}

#[derive(Deserialize)]
struct Approve {
    revision: i64,
}

async fn approve(ctx: Context, input: Approve) -> Result<Uuid, Fault> {
    let approved = json!({ "state": "approved" });
    ctx.update("Draft", ctx.target(), approved, input.revision)
        .await?;
    Ok(ctx.target())
}

#[derive(Deserialize)]
struct Misbehave {
    how: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(rename = "APP_GREETING")]
    greeting: String,
    #[serde(rename = "APP_MOST")]
    most: i64,
    #[serde(rename = "APP_OPEN")]
    open: bool,
}

async fn misbehave(ctx: Context, input: Misbehave) -> Result<Uuid, Fault> {
    let item = ctx.target();
    if let Some(held) = input.how.strip_prefix("one_each ") {
        let id = match held {
            "Item" => Some(item),
            "Human" => Some(ctx.caller()),
            "Tenant" => ctx.tenant(),
            _ => None,
        };
        if let Some(id) = id {
            ctx.hold(held, id).await?;
        }
        if !ctx.list("Reservation", json!({})).await?.is_empty() {
            return Err(Fault::invalid("one each"));
        }
        // The others count meanwhile.
        for _ in 0..30 {
            ctx.list("Item", json!({})).await?;
        }
    }
    let who = input.how.strip_prefix("who ");
    if let Some(other) = who {
        let me = ctx.get("Human", ctx.caller()).await?;
        assert!(me.text("name")?.starts_with("ben-"));
        let other = ctx.get("Human", other.parse().expect("an id")).await;
        assert!(matches!(other, Err(Fault::NotFound)));
    }
    let made = json!({ "item": item, "owner": ctx.caller(), "quantity": 1, "total": 1 });
    let made = ctx.create("Reservation", made).await?;
    if who.is_some() || input.how.starts_with("one_each ") {
        return Ok(made);
    }
    if let Some(id) = input.how.strip_prefix("hold ") {
        let id = id.parse().expect("an id");
        let hidden = ctx.hold("Reservation", id).await;
        assert!(matches!(hidden, Err(Fault::NotFound)));
        return ctx.hold("Reservation", made).await.map(|()| made);
    }
    let read = ctx.get("Item", item).await?;
    let version = read.int("version")?;
    match input.how.as_str() {
        "swallow" => {
            let free = ctx.update("Item", item, json!({ "price": 0 }), version);
            assert!(matches!(free.await, Err(Fault::Forbidden)));
            // Nor does anything after it.
            assert!(ctx.get("Item", item).await.is_err());
            Ok(made)
        }
        // Its own mistakes, and it carries on.
        "no_values" => {
            assert!(ctx.create("Reservation", 5).await.is_err());
            Ok(made)
        }
        "no_change" => {
            assert!(ctx.update("Item", item, 5, version).await.is_err());
            Ok(made)
        }
        "no_query" => {
            let query = json!({ "limit": "all" });
            assert!(ctx.list("Item", query).await.is_err());
            Ok(made)
        }
        "no_count" => {
            let query = json!({ "limit": 1 });
            assert!(ctx.count("Item", query).await.is_err());
            Ok(made)
        }
        "sums" => {
            let (all, no) = ("Reservation", json!({}));
            let large = json!({ "filters": [{ "field": "quantity", "op": "gt", "value": 2 }] });
            let asked = json!({ "sum": ["total"], "min": ["quantity"], "max": ["quantity"] });
            let sums = ctx.summary(all, asked).await?;
            let groups = ctx.summary(all, json!({ "by": ["quantity"] })).await?;
            let cost = ctx.summary("Item", json!({ "sum": ["cost"] })).await?;
            let none = if cost[0]["sum"]["cost"].is_null() {
                "none"
            } else {
                "some"
            };
            let says = format!(
                "{} {}, in all {} of {} to {}, in {} groups, large {} {}, cost {none}",
                ctx.list(all, &no).await?.len(),
                ctx.count(all, &no).await?,
                sums[0]["sum"]["total"],
                sums[0]["min"]["quantity"],
                sums[0]["max"]["quantity"],
                groups.len(),
                ctx.exists(all, &large).await?,
                ctx.count(all, &large).await?,
            );
            assert!(ctx.exists(all, &no).await?);
            Err(Fault::invalid(says))
        }
        "not_there" => {
            let none = ctx.get("Item", Uuid::new_v4()).await;
            assert!(matches!(none, Err(Fault::NotFound)));
            Ok(made)
        }
        "watch" => {
            let me = ctx.caller();
            ctx.add_member("Item", item, "watchers", me, version)
                .await?;
            let version = ctx.get("Item", item).await?.revision();
            ctx.remove_member("Item", item, "watchers", me, version)
                .await?;
            Ok(made)
        }
        "watch_late" => {
            let me = ctx.caller();
            ctx.add_member("Item", item, "watchers", me, version - 1)
                .await?;
            Ok(made)
        }
        "take_back" | "take_back_two" => {
            let quantity = if input.how == "take_back" { 1 } else { 2 };
            let values =
                json!({ "item": item, "owner": ctx.caller(), "quantity": quantity, "total": 1 });
            let other = ctx.create("Reservation", values).await?;
            ctx.delete("Reservation", other, None).await?;
            let gone = ctx.get("Reservation", other).await;
            assert!(matches!(gone, Err(Fault::NotFound)));
            Ok(made)
        }
        "a_hundred" | "a_hundred_and_one" => {
            // One is made already.
            let more = if input.how == "a_hundred" { 99 } else { 100 };
            for _ in 0..more {
                let values =
                    json!({ "item": item, "owner": ctx.caller(), "quantity": 1, "total": 1 });
                ctx.create("Reservation", values).await?;
            }
            Ok(made)
        }
        "bar" => {
            let me = ctx.caller();
            ctx.add_member("Item", item, "barred", me, version).await?;
            Ok(made)
        }
        "second_fails" => {
            let take = json!({ "stock": { "add": -1000 } });
            ctx.update("Item", item, take, version).await?;
            Ok(made)
        }
        "settings" => {
            let Settings {
                greeting,
                most,
                open,
            } = ctx.settings()?;
            Err(Fault::invalid(format!("{greeting} {most} {open}")))
        }
        "stranger" => Ok(Uuid::new_v4()),
        "broken" => Err(Fault::broken("a secret of the code")),
        "panic" => panic!("a secret of the code"),
        "hidden" if read.get("cost").is_none() => Err(Fault::invalid("hidden")),
        "missing" => ctx.get("Item", Uuid::new_v4()).await?.id(),
        "endless" => loop {
            ctx.list("Item", json!({ "limit": 1 })).await?;
        },
        "stall" => std::future::pending().await,
        how => Err(Fault::invalid(format!("no way to {how}"))),
    }
}

async fn shop(stock: i64) -> Shop {
    let settings = shared::settings(|name| match name {
        "approve" => "native:Draft.approve".into(),
        name => format!("native:Item.{name}"),
    });
    let db = crate::common::pool_for("Item", shared::MODELS, shared::RULES, &settings, &[]).await;
    let code = Operations::new()
        .operation("Item.reserve", reserve)
        .operation("Draft.approve", approve)
        .operation("Item.misbehave", misbehave)
        .time_limit(shared::TIME);
    Shop::new(World::start(db).await, code, stock).await
}

macro_rules! holds {
    ($($what:ident),* $(,)?) => {$(
        #[tokio::test]
        #[ignore]
        async fn $what() {
            shared::$what(shop(5).await).await;
        }
    )*};
}

holds!(
    only_the_operation_changes_the_stock,
    input_is_what_the_contract_says,
    many_race_for_the_last_ones,
    a_call_sent_again_is_made_once,
    nothing_lasts_of_what_failed,
    a_caught_mistake_undoes_all,
    a_set_changes_at_the_revision_read,
    code_deletes_and_makes_a_hundred_writes,
    a_limit_over_records_holds,
    a_caller_reads_their_own_record,
    a_draft_is_approved_as_it_was_read,
    a_token_gains_nothing_from_an_operation,
    every_interface_runs_it,
    sums_are_those_of_the_records_read,
    the_code_reads_its_settings,
);

/// Atom does not start with code that is not what the project declares.
#[tokio::test]
#[ignore]
async fn code_and_contract_agree_before_it_serves() {
    let shop = shop(0).await;
    let app = atom_app::atom_project().expect("app");
    let all = |ops: Operations| {
        ops.operation("Draft.approve", approve)
            .operation("Item.misbehave", misbehave)
    };
    let why = |ops: Operations| ops.check(app).expect_err("refused");
    let says = why(all(Operations::new()));
    assert!(says.contains("does not register"), "{says}");
    let good = || all(Operations::new().operation("Item.reserve", reserve));
    let says = why(good().operation("Item.reserve", reserve));
    assert!(says.contains("twice"), "{says}");
    let says = why(good().operation("Item.resrve", reserve));
    assert!(says.contains("no operation"), "{says}");
    let says = why(all(Operations::new().operation("Item.reserve", approve)));
    assert!(says.contains("missing field `revision`"), "{says}");
    // The settings are read before, and all that is wrong with them is said.
    let says = why(good());
    assert!(says.contains("APP_GREETING was not read"), "{says}");
    let from = |name: &str| match name {
        "APP_MOST" => Ok("hunter2".into()),
        _ => Err(std::env::VarError::NotPresent),
    };
    let says = good().settings(app, from).expect_err("refused");
    let (greeting, most) = ("APP_GREETING is not set", "APP_MOST must be a whole");
    assert!(says.contains(greeting) && says.contains(most), "{says}");
    assert!(!says.contains("hunter2"), "{says}");
    let read = good().settings(app, shared::env).expect("read");
    assert_eq!(read.check(app), Ok(()));
    // An operation that needs its event sent does not run where none is.
    let mut state = shop.w.state.clone();
    state.config.events.amqp_url = None;
    let says = atom_api::app::unready(&state).expect_err("no events");
    assert!(says.contains("Draft.approve"), "{says}");
}

/// A context kept after the operation answers nothing, and a read left under
/// way when it answers fails it: on one connection, which nobody else has.
#[tokio::test]
#[ignore]
async fn a_context_is_good_for_one_run() {
    let kept: std::sync::Arc<std::sync::Mutex<Option<Context>>> = Default::default();
    let mut shop = shop(5).await;
    let one = shop.w.state.pool().clone();
    let config = atom::db::testing::pool_config();
    shop.w.state.db = one.with_max_connections(1, &config).await.expect("one");
    let keep = kept.clone();
    let code = Operations::new()
        .operation("Draft.approve", approve)
        .operation("Item.misbehave", misbehave)
        .operation("Item.reserve", move |ctx: Context, input: Reserve| {
            *keep.lock().unwrap() = Some(ctx.clone());
            async move {
                if input.quantity == 2 {
                    let late = ctx.clone();
                    tokio::spawn(
                        async move { while late.list("Item", json!({})).await.is_ok() {} },
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                reserve(ctx, input).await
            }
        });
    shop.w.state = shop.w.state.clone().with_operations(code);
    assert_eq!(shop.reserve(1, None).await.0, 200);
    let late = kept.lock().unwrap().take().expect("kept");
    let told = late.get("Item", shop.item).await;
    assert!(matches!(told, Err(Fault::Broken(_))), "{told:?}");
    // It lasts or not, whole; what must not be is a connection lost.
    let (status, _) = shop.reserve(2, None).await;
    let left = shop.now().await;
    let whole = match status.is_success() {
        true => (2, 2),
        false => (4, 1),
    };
    assert_eq!((left.0, left.1), whole);
    assert_eq!(shop.reserve(1, None).await.0, 200);
}

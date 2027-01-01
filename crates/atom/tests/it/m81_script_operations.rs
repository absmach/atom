//! An app's named operations, as scripts of its project. What must hold of
//! them is in `common::operations`, the same as for functions of Rust. On
//! PostgreSQL and SQLite.

use atom_app::operations::{Context, Fault, Input, Operations};
use axum::http::StatusCode;
use serde_json::json;

use crate::common::{
    app::World,
    operations::{self as shared, Shop},
};

const RESERVE: &str = r#"
import type { Operation } from "./atom"
import { total } from "./shared/price"

export const reserve: Operation<"Item.reserve"> = async ({ db, target, caller, fail }, input) => {
  if (input.quantity <= 0n) fail("quantity must be more than 0")
  const item = await db.Item.get(target)
  await db.Item.update(target, { stock: { add: -input.quantity } }, item.version)
  const reservation = await db.Reservation.create({
    item: target,
    owner: caller.id,
    quantity: input.quantity,
    total: total(item.price, input.quantity),
    note: input.note,
  })
  return { reservation, remaining: item.stock - input.quantity, note: input.note }
}
"#;

const PRICE: &str = r#"
export function total(price: bigint, quantity: bigint): bigint {
  return price * quantity
}
"#;

const APPROVE: &str = r#"
import type { Operation } from "./atom"

export const approve: Operation<"Draft.approve"> = async ({ db, target }, input) => {
  await db.Draft.update(target, { state: "approved" }, input.revision)
  return target
}
"#;

const MISBEHAVE: &str = r#"
import type { Context, Operation } from "./atom"

let calls = 0

const caught = async (what: () => Promise<unknown>) => {
  try {
    await what()
  } catch (e) {
    return e
  }
  throw new Error("nothing went wrong")
}

export const misbehave: Operation<"Item.misbehave"> = async (context: Context, { how }) => {
  const { db, target, caller, fail } = context
  if (calls++ > 0) throw new Error("the call before left something behind")
  const [first, held] = how.split(" ")
  if (first === "one_each") {
    if (held === "Item") await db.Item.hold(target)
    if (held === "Human") await db.Human.hold(caller.id)
    if (held === "Tenant") await db.Tenant.hold(context.tenant!)
    if ((await db.Reservation.list()).length > 0) fail("one each")
    // The others count meanwhile.
    for (let n = 0; n < 30; n++) await db.Item.list()
  }
  if (first === "who") {
    if (!(await db.Human.get(caller.id)).name.startsWith("ben-")) fail("another name")
    const e = await caught(() => db.Human.get(held))
    if ((e as { code: string }).code !== "not_found") fail("another error")
  }
  const made = await db.Reservation.create({ item: target, owner: caller.id, quantity: 1n, total: 1n })
  if (first === "one_each" || first === "who") return made
  if (first === "hold") {
    const e = await caught(() => db.Reservation.hold(held))
    if ((e as { code: string }).code !== "not_found") fail("another error")
    await db.Reservation.hold(made)
    return made
  }
  const item = await db.Item.get(target)
  switch (how) {
    case "swallow": {
      let code
      try {
        await db.Item.update(target, { price: 0n }, item.version)
      } catch (e) {
        code = (e as { code: string }).code
      }
      return code === "forbidden" ? made : fail("not refused")
    }
    // Its own mistakes, and it carries on.
    case "no_values":
      await caught(() => db.Reservation.create(5 as any))
      return made
    case "no_change":
      await caught(() => db.Item.update(target, 5 as any, item.version))
      return made
    case "no_query":
      await caught(() => db.Item.list({ limit: "all" as any }))
      return made
    case "no_count":
      await caught(() => db.Item.count({ limit: 1 } as any))
      return made
    case "sums": {
      const large = { filters: [{ field: "quantity" as const, op: "gt" as const, value: 2n }] }
      const all = db.Reservation
      const [one] = await all.summary({ sum: ["total"], min: ["quantity"], max: ["quantity"] })
      const groups = await all.summary({ by: ["quantity"] })
      const [{ sum }] = await db.Item.summary({ sum: ["cost"] })
      if (!(await all.exists())) return made
      const read = `${(await all.list()).length} ${await all.count()}`
      const sums = `${one.sum.total} of ${one.min.quantity} to ${one.max.quantity}`
      const none = `${await all.exists(large)} ${await all.count(large)}`
      return fail(`${read}, in all ${sums}, in ${groups.length} groups, large ${none}, cost ${sum.cost ?? "none"}`)
    }
    // What it answers is not what it declares.
    case "a_number":
      return 5 as any
    case "nothing":
      return undefined as any
    case "too_large":
      await caught(() => db.Item.update(target, { stock: 2n ** 63n }, item.version))
      return made
    case "too_large_then_more":
      await caught(() => db.Item.update(target, { stock: 2n ** 63n }, item.version))
      await caught(() => db.Item.get(target))
      return made
    case "a_function":
      await caught(() => db.Item.update(target, { name: (() => "x") as any }, item.version))
      return made
    case "no_id":
      await caught(() => db.Item.get("chair"))
      return made
    case "no_revision":
      await caught(() => db.Item.update(target, { stock: 1n }, "one" as any))
      return made
    case "not_there": {
      const e = await caught(() => db.Item.get("6f0ed02c-3f49-4b6f-a3a6-94b8a6b6f2a1"))
      return (e as { code: string }).code === "not_found" ? made : fail("another error")
    }
    case "watch": {
      await db.Item.addMember(target, "watchers", caller.id, item.version)
      const { version } = await db.Item.get(target)
      await db.Item.removeMember(target, "watchers", caller.id, version)
      return made
    }
    case "watch_late":
      await db.Item.addMember(target, "watchers", caller.id, item.version - 1n)
      return made
    case "take_back":
    case "take_back_two": {
      const quantity = how === "take_back" ? 1n : 2n
      const other = await db.Reservation.create({ item: target, owner: caller.id, quantity, total: 1n })
      await db.Reservation.delete(other)
      const e = await caught(() => db.Reservation.get(other))
      return (e as { code: string }).code === "not_found" ? made : fail("still there")
    }
    case "a_hundred":
    case "a_hundred_and_one":
      // One is made already.
      for (let n = how === "a_hundred" ? 99 : 100; n > 0; n--)
        await db.Reservation.create({ item: target, owner: caller.id, quantity: 1n, total: 1n })
      return made
    case "bar":
      await db.Item.addMember(target, "barred", caller.id, item.version)
      return made
    case "second_fails":
      await db.Item.update(target, { stock: { add: -1000n } }, item.version)
      return made
    case "settings": {
      const { settings } = context
      const more = Object.keys(settings).length !== 3 || !Object.isFrozen(settings)
      if (more || "ATOM_KEY_ENCRYPTION_KEY" in settings) throw new Error("more than was declared")
      return fail(`${settings.APP_GREETING} ${settings.APP_MOST + 0n} ${settings.APP_OPEN}`)
    }
    case "stranger":
      return "6f0ed02c-3f49-4b6f-a3a6-94b8a6b6f2a1"
    case "half_a_word":
      console.log("😀".slice(0, 1))
      return fail("no 😀".slice(0, 4))
    case "values": {
      const about = { lat: 45.25, all: [1, 2n, -0.5, 1e300], none: null }
      const values = { item: target, owner: caller.id, quantity: 1, total: 1n }
      const first = await db.Reservation.create({ ...values, note: "ab😀".slice(0, 3), about })
      const read = await db.Reservation.get(first)
      return db.Reservation.create({ ...values, note: read.note, about: read.about })
    }
    case "panic":
    case "broken":
      throw new Error("a secret of the code")
    case "hidden":
      return item.cost == null ? fail("hidden") : made
    case "missing":
      return (await db.Item.get("6f0ed02c-3f49-4b6f-a3a6-94b8a6b6f2a1")).id
    case "endless":
      for (;;) await db.Item.list({ limit: 1 })
    case "stall":
      return new Promise(() => {})
    case "spin":
      for (;;) {}
    case "hoard": {
      const all: string[][] = []
      for (;;) all.push(new Array(100000).fill("x"))
    }
    case "deep": {
      const down = (n: number): number => 1 + down(n + 1)
      return String(down(0))
    }
    case "no_wait":
      db.Item.update(target, { stock: { add: -1n } }, item.version)
      return made
    case "half":
      await db.Item.update(target, { stock: 0.5 as unknown as bigint }, item.version)
      return made
    case "caught":
      try {
        fail("no")
      } catch {}
      return made
    default:
      return (globalThis as any)[how] === undefined ? fail("nothing") : made
  }
}
"#;

async fn shop(stock: i64) -> Shop {
    let settings = shared::settings(|name| format!("operations/{name}.ts#{name}"));
    let files = [
        ("operations/reserve.ts", RESERVE),
        ("operations/shared/price.ts", PRICE),
        ("operations/approve.ts", APPROVE),
        ("operations/misbehave.ts", MISBEHAVE),
    ];
    let db =
        crate::common::pool_for("Item", shared::MODELS, shared::RULES, &settings, &files).await;
    let app = atom_app::atom_project().expect("app");
    let code = atom_js::with_scripts(app, Operations::new().time_limit(shared::TIME));
    let code = code.await.unwrap_or_else(|e| panic!("{e}"));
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

/// A script that runs away is stopped, one that reaches for more than it is
/// given finds nothing, and the next one runs.
#[tokio::test]
#[ignore]
async fn a_script_that_runs_away_is_stopped() {
    let shop = shop(5).await;
    let before = shop.now().await;
    for (how, status, says) in [
        (
            "spin",
            503,
            "the operation took too long: nothing of it lasts",
        ),
        ("hoard", 500, "internal error"),
        ("deep", 500, "internal error"),
        ("no_wait", 500, "internal error"),
        ("a_number", 500, "internal error"),
        ("nothing", 500, "internal error"),
        ("half", 400, "`stock` is not an integer"),
        ("caught", 400, "no"),
        ("half_a_word", 400, "no \u{fffd}"),
        // None of these is there.
        ("process", 400, "nothing"),
        ("require", 400, "nothing"),
        ("fetch", 400, "nothing"),
        ("os", 400, "nothing"),
        ("std", 400, "nothing"),
        ("Deno", 400, "nothing"),
    ] {
        let input = json!({ "how": how });
        let (is, answer) = shop.call("Item.misbehave", shop.item, input).await;
        assert_eq!(
            (is.as_u16(), &answer["error"]),
            (status, &json!(says)),
            "{how}"
        );
        assert_eq!(shop.now().await, before, "{how}");
    }
    assert_eq!(shop.reserve(1, None).await.0, 200);
}

/// What is wrong before Atom is even asked counts as much as what Atom refuses.
#[tokio::test]
#[ignore]
async fn a_mistake_that_never_reached_atom_undoes_all() {
    let shop = shop(5).await;
    for (how, status) in [
        ("too_large", 400),
        ("too_large_then_more", 400),
        ("a_function", 500),
        ("no_id", 500),
        ("no_revision", 500),
    ] {
        let status = StatusCode::from_u16(status).expect("a status");
        shared::leaves_nothing(&shop, how, status).await;
    }
    assert_eq!(shop.reserve(1, None).await.0, 200);
}

/// What a script writes is what it had, and what it read before.
#[tokio::test]
#[ignore]
async fn a_script_loses_nothing_of_a_value() {
    let shop = shop(5).await;
    let input = json!({ "how": "values" });
    let (status, made) = shop.call("Item.misbehave", shop.item, input).await;
    assert_eq!(status, 200, "{made}");
    let get = json!({ "model": "Reservation", "id": made["result"] });
    let (_, held) = shop.post(&shop.ben, "get", get).await;
    // Half a character is no text: it is replaced, as JSON.stringify's reader does.
    assert_eq!(held["note"], json!("ab\u{fffd}"));
    let about = json!({ "lat": 45.25, "all": [1, 2, -0.5, 1e300], "none": null });
    assert_eq!(held["about"], about);
}

/// Code moves from a script to Rust and its callers see nothing of it: a
/// request sent again under its key is answered as it was, and not made anew.
#[tokio::test]
#[ignore]
async fn a_key_outlives_the_code_that_answered() {
    let mut shop = shop(5).await;
    let (status, first) = shop.reserve(2, Some("moved")).await;
    assert_eq!(status, 200, "{first}");
    let now = shop.now().await;

    let other = |_: Context, _: Input| async { Err::<(), _>(Fault::invalid("other code")) };
    let names = ["reserve", "approve", "misbehave"];
    let code = names.into_iter().fold(Operations::new(), |all, name| {
        all.operation(&format!("operations/{name}.ts#{name}"), other)
    });
    shop.w.state = shop.w.state.with_operations(code);
    assert_eq!(shop.reserve(2, Some("moved")).await, (status, first));
    assert_eq!(shop.now().await, now);
    let (status, says) = shop.reserve(2, None).await;
    assert_eq!(
        (status.as_u16(), &says["error"]),
        (400, &json!("other code"))
    );
}

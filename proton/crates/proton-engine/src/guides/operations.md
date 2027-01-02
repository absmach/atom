# Operations: an app's own code in Atom

An operation is one step on Atom's records, run by Atom in one transaction, as
the person who called it, under the rules. A job has Atom run one later, by
itself: section 7. A function calls other services, and a hook is called by one:
section 8. There is no other way to run code in Atom: no routes. Read the `cedar`
guide for the rules.

## 1. Does it need code?

Take the first that is enough:

| The step | Use |
|---|---|
| One write, and the rules can say who and when | the rules alone |
| A limit, a unique value, no two at the same time, once only | `@check`, `@unique`, `@no_overlap`, `@once` |
| Several writes, whose values the client may choose | `POST /app/write` |
| Read, decide, then write; or a value the client must not choose | **an operation** |
| The same step later, each night, or after another write | an operation, and **a job** that runs it: section 7 |
| True at a time, such as "open until Friday" | a rule or a filter that compares with the time, and no job |
| Call another service: mail, a payment, an AI, and hear from it | **a function** and **a hook**: section 8 |
| Tell systems of the person's own of each write | an event (AMQP), and a server that hears it |
| Minutes of work, files, npm packages | **a job** that waits for a server of your own: the `backend` guide, section 8 |

Do not write an operation that only creates or updates one record with what it
was given. Do not repeat a rule in code: the rules hold there too.

## 2. Declare it

In the schema, an action of a model of your own:

```cedar
action "reserve" appliesTo { principal: [Human], resource: [Item] };
```

In `proton.toml`, named `<Model>.<action>`:

```toml
[operations."Item.reserve"]
input = { quantity = "Long", "note?" = "String" }
result = { reservation = "Reservation", remaining = "Long" }
handler = "operations/reserve.ts#reserve"
```

- Input types: `Long`, `String`, `Bool`, an enum that some model uses, or a model
  (the id of one of its records). `?` in the name makes it optional.
- It is called on one record, the target. To start something new, call it on
  what it belongs to: `Shop.open_order` on the shop.
- `result` is what it answers with: one type (`result = "Reservation"`, the id of
  a record), or named values of the same types. Give what the caller needs next
  and would otherwise ask for again, as how many are left. A record in it is the
  target, or one that the code read or wrote; its id lets nobody read it who may not.
- Leave out what the server can find itself. Never take a price, a total, an
  owner or a status as input.

A number or a text that the code needs, and no caller sends:

| It | Is |
|---|---|
| is the same everywhere | a constant in the code |
| differs by tenant, or somebody changes it in the app | a field of a record, such as `shop.max_per_reservation` |
| differs by installation, and who runs the app sets it | a **setting** |
| is a password or a key | a **secret**, which only the function or hook that names it gets: section 8 |

A setting is an environment variable that `proton.toml` declares:

```toml
[settings]
APP_MAX_PER_RESERVATION = { type = "Long", default = 5 }
APP_CURRENCY = "String"          # no default: Atom does not start without it
```

- The name begins with `APP_`, in capitals. The types are `Long`, `String` and
  `Bool` (`true` or `false`). An empty variable is one that is not set.
- Give a default wherever one makes sense, and tell the person which settings
  have none: they have to set those.
- For `atom run`, put `APP_CURRENCY=EUR` in `.env` beside `proton.toml`; Atom
  starts again when it changes. For `atom deploy`, it is in `deploy/.env`. Do
  not write a person's `.env` over: add your line.
- The rules cannot read a setting. What a rule needs is a field of a record.
- The `check` tool lists them as `settings`. If it does not, this `atom` is too old for
  them: say so, and have the person update it with the plugin and Atom's image.

## 3. The rules

Always two, and often a third:

```cedar
// 1. Who may call it.
permit (principal, action in [Action::"read", Action::"reserve"], resource is Item)
when { principal in resource.shop.member };

// 2. What it may do that the caller may not do alone.
permit (principal, action == Action::"update", resource is Item)
when { context.operation == "Item.reserve" && principal in resource.shop.member };

// 3. The fields it does not change: a field with a rule of its own is changed
//    by that rule alone.
permit (principal, action in [Action::"update.name", Action::"update.price"], resource is Item)
when { principal in resource.shop.admin };
```

- Only Atom sets `context.operation`. Keep the membership or owner condition
  beside it: it says *what* runs, not *who* calls.
- **Without rule 3, rule 2 opens every field of the record.** List the fields of
  the model and give each that the operation does not change a rule of its own.
  One that nobody ever changes, as who a loan is for, gets a `forbid`:
  `forbid (principal, action == Action::"update.reader", resource is Loan);`.
  `prove` finds a caller you forgot here ("can set it so that they keep …"),
  also from one operation to another. Fix the rules, not the proof.
- The code reads as the caller. A field they may not read comes as `null`, and a
  record they may not read is "not found". A `list` leaves it out and says
  nothing: an operation that has to know there is none ("has it links?") is only
  for callers who may read them all, or it passes when it should not. And if
  somebody may make one at the same moment, make it in an operation too, and let
  both change the same record: then the second of the two runs again.
- Of people, it reads the caller (`db.Human.get(caller.id)`) and those who belong to the tenant
  alone. Most belong to none: where others should see who it was, as on a loan, keep the name on
  the record.
- Writes need rules too: a `create` rule for each model it creates, with
  `context.operation` where nothing else may create it.

Add to `access.tests.toml`, for each operation: the caller may run it, someone
else may not; the write is refused without it and allowed with
`context = { operation = "Item.reserve" }`; each protected field stays refused
with it (`action = "update"`, `field = "price"`). Add a property:

```cedar
@never("a customer changes an item outside of reserving")
permit (principal, action == Action::"update", resource is Item)
when { !(principal in resource.shop.admin) && context.operation != "Item.reserve" };
```

## 4. The code

Run `check` first: it writes `operations/atom.d.ts` from the models. **Read that
file**: it has every model with its fields, what create and update take, and the
input and the result of each operation. Do not edit it, and commit it.

```ts
import type { Operation } from "./atom"

export const reserve: Operation<"Item.reserve"> = async ({ db, target, caller, settings, fail }, input) => {
  if (input.quantity <= 0n) fail("quantity must be more than 0")
  if (input.quantity > settings.APP_MAX_PER_RESERVATION) fail("too many at a time")
  const item = await db.Item.get(target)
  if (item.stock < input.quantity) fail(`only ${item.stock} left`)

  await db.Item.update(target, { stock: { add: -input.quantity } }, item.version)
  const reservation = await db.Reservation.create({
    item: target,
    owner: caller.id,
    quantity: input.quantity,
    total: item.price * input.quantity,
    note: input.note,
  })
  return { reservation, remaining: item.stock - input.quantity }
}
```

| Do | Because |
|---|---|
| Write numbers as `1n`, and compare with `1n` | Every number is a `bigint`. `1` beside one is a type error, or throws |
| `await` every call of `db`, one after another | They share one transaction. One left open fails the operation |
| Pass the `@revision` you read as the last argument of `update`, `delete`, `addMember` and `removeMember`, and read again before the next change | On PostgreSQL a record you only read may change before you commit. A model with a revision refuses a change without it. A caller's own `revision` is Atom's, and takes no part |
| Take with `{ add: -n }`, and hold the limit with `@check` in the model | Two at once then both count, and nobody takes what is not there |
| For a limit over several records ("3 loans at a time"), first `await db.Human.hold(caller.id)`, or hold whatever the limit is for, then `count` | Two calls at once both count the same, and both pass. Of two that hold one record, the second runs again after the first |
| Hold the narrowest record, in every operation that counts, and allow the create only where `context.operation` names one of them | Calls that hold the same record take turns. A create outside of them goes around the limit |
| `if (!card) return fail("…")` before you use what may be missing | TypeScript does not see that `fail` ends the function without `return` |
| Say no with `fail("why")`, in words for the person | They read it, with 400. A thrown `Error` is a 500 that says nothing |
| Keep nothing outside the function | It runs again from its start when another write came first |
| Ask `exists`, `count` or `summary` (groups, sums) instead of reading a `list` to count it | The database does it, with what the operation wrote so far. Like a `list`, they leave out what the caller may not read: a limit over all records needs a number kept in one of them |
| Page a `list`: at most 1000 records, 50 without `limit` | It says nothing when there are more |

An operation has no `fetch`, `process.env` (use `settings`), `Date.now` to rely on (use `now`), `setTimeout`,
file or npm package. Files in `operations/` may import each other. A read or
write that is refused, or given what it cannot take, ends the operation, also
when the code catches it. Only the "not found" of a `get` or `hold` may be caught. Limits: 5
seconds, 1000 reads and writes, of which 100 writes.

## 5. Check and try it

1. `check` until it has no problems. `P0190` to `P0196` are about operations,
   `P0200` to `P0203` about jobs, `P0204` about functions and hooks.
2. `P0198` is a type error, such as a wrong field or a `1` for `1n`. `P0199` says
   that no TypeScript checked the types: ask to install it, or say that they were
   not checked.
3. Write a `[[call]]` in `access.tests.toml` for what it does, for each `fail`, and for
   somebody who may not. Atom runs the code on the records of the tests, in
   Docker, and keeps nothing:

   ```toml
   [[call]]
   caller = "human:11"
   tenant = 1
   operation = "Item.reserve"
   id = 100
   input = { quantity = 2 }      # a record is its id of the tests
   expect = "done"               # or 400, 403, 404, 409
   # says = "only 3 left"        # words of a refusal
   result = { remaining = 1 }    # some of what it answers with
   after = [                     # of what is done: the records then
     { model = "Item", id = 100, has = { stock = 1 } },
     { model = "Reservation", has = { item = 100, total = 9800 } },  # some record has these
     # { model = "Item", id = 100, gone = true },
   ]
   ```

   Put `now = 1700000000` at the top of the file when the code reads the time.
4. `test` and `prove`. `calls_not_run` says why no call was made: Docker does
   not run, or a migration is missing (`migrate`). Report these calls as unverified even if no failures appear.
   The CLI exits unsuccessfully on skipped calls. `atom test --no-calls` explicitly skips this check.
5. What calls do not show is the app around it. `atom run .` starts it with its
   seeds and says its address. Everyone signs in with `atom-development`:

   ```bash
   token=$(curl -fsS "$base/auth/login" -H 'Content-Type: application/json' \
     -d '{"identifier":"Ben","secret":"atom-development"}' | jq -er .token)
   curl -sS "$base/app/execute" -H "Authorization: Bearer $token" \
     -H 'Content-Type: application/json' \
     -d '{"tenant_id":"…","operation":"Item.reserve","id":"…","input":{"quantity":2}}'
   ```

   Try the same write through `/app/update` (must be 403), and the same
   `retry_key` twice (once made). A 500 has its reason, with the line of the
   script, in the output of `atom run`.
6. Report which of these you ran. If the calls were not made, say that the code
   has not run.

## 6. Call it from the app

`POST /app/execute` with `tenant_id`, `operation`, `id`, `input`, and a
`retry_key` made once for each time the person asks (a new UUID, kept over
retries). The typed clients that `[clients]` in `proton.toml` names have a call
for each operation, make the key, and are written again by `check`. Show the
person the `error` of a 400. To know whether to offer it, ask `/app/check` with
the action, `reserve`. GraphQL at `/app/graphql` has it as `itemReserve`, MCP
has `app_execute`.

## 7. Run it later: jobs

A job runs an operation by itself, in `proton.toml`:

```toml
[jobs.release_unpaid]
after = "Reservation.create"    # or an operation that answers with one record
delay = "15m"                   # 30s, 15m, 6h, 2d; at once without it
run = "Reservation.release"
role = "shop-jobs"

[jobs.mark_overdue]
every = "1d"                    # 15m, 6h, 1d, 7d: once in each tenant
at = "02:00"                    # UTC
run = "Company.mark_overdue"    # an operation on the tenant
role = "lending-jobs"

[jobs.publish]                  # neither: the code starts it
run = "Post.publish"
role = "blog-jobs"

[jobs.render_report]            # on, and no run: a server of yours does it
after = "Report.create"
on = "Report"
role = "report-worker"
```

The last is for work of minutes or with a package, and only then: it needs a server that runs all the time. Read the
`backend` guide, section 8. What follows is about those with `run`.

- It runs as a service of Atom's with the platform role `role`, in no tenant. Declare the action
  with `principal: [ServiceAccount]`, and write its rules with `principal is ServiceAccount` and
  `context.platform_roles.contains("shop-jobs")`: the action, each `read`, and each write with
  `context.operation`, as in section 3. Give it the least it needs, and a role that no person has.
- The operation takes no input that it needs: it reads its record. **Look first whether there is still
  something to do**: the customer may have paid. Return then; that is no error.
- In code: `await jobs.enqueue("publish", id)` runs it when this operation has ended,
  `await jobs.schedule("publish", id, at)` at a time in seconds. On the target, or a record the code read or wrote.
  A record has one job of a name: starting it again moves it, so there is nothing to cancel when a date changes.
- For more than 100 writes, do 50 and `enqueue` the same job for the same record while there are more. In an operation on
  the tenant, filter the `list` so that what is done does not come again.
- A `fail`, or a rule that says no, is not tried again: it waits in `GET /app/jobs?failed=true` for a person. An error
  or a conflict is tried again for a day. So do not `fail` where there is nothing to do.
- In the running app, use the MCP tools `app_jobs` to inspect runs and `app_retry_job` to retry a failure. Proton’s local MCP server handles authoring.
- Test the operation with a `[[call]]` as the service: `caller = "service:20"` from a `ServiceAccount` fixture,
  `platform_roles = ["shop-jobs"]`, `expect = "done"`, and once more on a record where it does nothing. Write also a case
  that a person may not call it, and a property that only the job does what it does.
- To see it run, write `delay = "1m"` for a moment, use the app in `atom run`, and read the record. Put the delay back.

## 8. Call other services: functions and hooks

```toml
[functions."Reservation.checkout"]      # called as an operation is, or by a job
result = { url = "String" }
handler = "operations/pay.ts#checkout"
hosts = ["api.pay.example"]             # the only ones its fetch reaches, over HTTPS
secrets = ["APP_PAY_KEY"]               # environment variables that only this code gets

[hooks.payment]                         # POST /app/hooks/payment, called by the service
role = "shop-payments"
handler = "operations/pay.ts#heard"
secrets = ["APP_PAY_SIGNS"]
```

```ts
import type { AppFunction, Hook } from "./atom"

export const checkout: AppFunction<"Reservation.checkout"> = async ({ db, target, id, secrets, fetch, fail }) => {
  const reserved = await db.Reservation.get(target)
  if (reserved.paid) return fail("it is paid")
  const answer = await fetch("https://api.pay.example/v1/sessions", {
    headers: { authorization: `Bearer ${secrets.APP_PAY_KEY}`, "idempotency-key": `${id}:session` },
    form: { amount: reserved.total, currency: "eur", reference: target },   // or json, or body
  })
  if (!answer.ok) throw new Error(`the payment service answered ${answer.status}: ${answer.text()}`)
  return { url: answer.json().url }
}

export const heard: Hook<"payment"> = async ({ secrets, crypto, run, fail }, { body, headers, query }) => {
  const signed = crypto.hex(crypto.hmac(secrets.APP_PAY_SIGNS, body))
  if (!crypto.same(signed, headers["x-signature"] ?? "")) fail("the signature is not right")
  const event = JSON.parse(body)
  if (event.type === "paid") await run("Reservation.pay", event.reference, {})
}
```

- A function has **no transaction**: its `db` only reads. It writes with `run("Model.operation", id, input)`, and what
  that wrote stays, also when the function fails later. Write the operation first, with its `[[call]]`.
- It needs the rules of an operation: an action of the schema and a rule for who calls it. What it reads and runs is
  decided for the same caller. An operation that only a function may run has `context.function == "Reservation.checkout"`
  in its rule.
- **Send `id` as the key of every request that does something** (`${id}:charge`): it is the same when a job tries
  again and when a client sends a call again. With `{ key }` as the last argument, `run` does an operation once too. If the
  service takes no key, ask it first whether the thing was done.
- Look at `answer.ok`: a 404 is an answer. No answer is an error with the `code` `"unreachable"`: the service may have done
  it or not. Redirects are not followed.
- **A hook is open to everyone.** Check the signature as the documentation of the service says, before anything else,
  on `body` as it is, with `crypto.same`, and its time if it signs one. Messages come twice, late and in any order: the
  operation looks whether there is still something to do.
- A hook is in no tenant: `db.X.get(id)`, `db.X.find("field", text)` (one record of any tenant; mark the field
  `@unique`) and `run`, each in the tenant of the record. Its role is as that of a job: `principal is ServiceAccount` and
  `context.platform_roles.contains("shop-payments")`, for each `read`, the operation and its writes.
- Mail after a write is a job that runs a function (`run = "Reservation.send_receipt"`), and the person does not wait.
  Start it with `jobs.enqueue` in the operation, where something really changed. With `after` it would start at each call, so
  twice when a service says the same twice.
  Throw where it should try again, and `fail` where that is of no use.
- Name only the hosts and secrets that the code uses. Each new one waits for a person in `atom release`. Tell the person
  the name of each secret, where to get it, and the address of the hook to give to the service. They put the secret in `.env` (a test key)
  and in `deploy/.env`: Atom does not start without it. Never ask for a secret in the conversation, and never write one in a file.
- To try it without the service, write a small stand-in in `compose.yaml` and open it:
  `services: { atom: { environment: { ATOM_APP_LOCAL_HOSTS: "pay:9000" } } }`, with `pay:9000` in `hosts` and
  `http://pay:9000` in the code. Keep the address in a setting, so that the code stays the same. `[[call]]` tests no function.
- Limits: 30 seconds for a call and a hook, 60 in a job, 8 MB for a body, 1 MB for what a hook gets.

## 9. In Rust

Move an operation to Rust when it needs a crate, or when its time was measured
and is too much; not before. The rules, the declaration, the callers and the
stored retry keys stay. Only `handler` changes, to `native:Item.reserve`, and a
program of yours takes the place of `atom-server`:

```rust
use atom::program::{Atom, Context, Fault};

#[derive(serde::Deserialize)]
struct Reserve { quantity: i64, note: Option<String> }

#[derive(serde::Deserialize)]
struct Settings {
    #[serde(rename = "APP_MAX_PER_RESERVATION")]
    max_per_reservation: i64,
}

/// As `result` in proton.toml. For a single value, answer with that.
#[derive(serde::Serialize)]
struct Reserved { reservation: uuid::Uuid, remaining: i64 }

async fn reserve(ctx: Context, input: Reserve) -> Result<Reserved, Fault> {
    if input.quantity <= 0 {
        return Err(Fault::invalid("quantity must be more than 0"));
    }
    if input.quantity > ctx.settings::<Settings>()?.max_per_reservation {
        return Err(Fault::invalid("too many at a time"));
    }
    let item = ctx.get("Item", ctx.target()).await?;
    let remaining = item.int("stock")? - input.quantity;
    if remaining < 0 {
        return Err(Fault::invalid("not enough left"));
    }
    let less = serde_json::json!({ "stock": { "add": -input.quantity } });
    ctx.update("Item", ctx.target(), &less, item.revision()).await?;
    // … let reservation = ctx.create("Reservation", &values).await?;
    Ok(Reserved { reservation, remaining })
}

fn main() -> anyhow::Result<()> {
    Atom::new().operation("Item.reserve", reserve).run()
}
```

Use checked arithmetic (`checked_mul`) for money. To run it with `atom run` or
`atom deploy`, build an image of the program and name it in `ATOM_IMAGE`. The
person then builds and upgrades it: say so before you choose Rust.

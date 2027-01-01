//! The types an app's operations are written against, from its schema.

use std::collections::BTreeMap;
use std::fmt::Write;

use proton_core::api::{shapes, Kind, Value};
use proton_core::jobs::Job;
use proton_core::operations::{Answer, Input, InputType, Operation};
use proton_core::schema::Schema;
use proton_core::settings::Setting;

/// Where [`types`] go in the project.
pub const TYPES_FILE: &str = "operations/atom.d.ts";

const HEAD: &str = r#"// What Atom gives the operations of this app. Written from the schema and
// proton.toml: do not edit it.
//
//   import type { Operation } from "./atom"
//   export const reserve: Operation<"Item.reserve"> = async ({ db, target, caller, fail }, input) => { … }
//
// An operation runs in one transaction, as its caller: all that it writes
// lasts, or none. It may run again from its start, so it keeps nothing outside
// `db`. Wait for each read and write (`await`), one after another. Every
// number is a bigint: 1n.

/** The id of a record. */
export type Id = string

/** Another value for a number, or how much to add to the one it holds. */
export type Change = bigint | { add: bigint }

export interface Filter<F> {
  field: F
  op: "eq" | "ne" | "lt" | "le" | "gt" | "ge" | "in" | "is_null" | "not_null"
  value?: string | bigint | boolean
  /** For `in`. */
  values?: (string | bigint | boolean)[]
}

/** Of JSON, only whether there is any. */
export interface Present<F> {
  field: F
  op: "is_null" | "not_null"
}

/** Which records. All of them without it. */
export interface Matching<F, Json = never> {
  /** All of them hold. */
  filters?: (Filter<F> | Present<Json>)[]
  /** Words to find in the fields marked `@search`. */
  search?: string
}

export interface List<F, Json = never> extends Matching<F, Json> {
  sort?: { field: F; desc?: boolean }
  /** At most 1000; 50 without it. */
  limit?: bigint | number
  /** Where the page before ended: its last record's value of the sort, and id. */
  after?: { sort?: string | bigint | boolean | null; id: Id }
}

/** The fields that hold numbers. A time is one too, but has no sum and no average. */
type Numbers<M> = { [K in keyof M]-?: NonNullable<M[K]> extends bigint ? K : never }[keyof M] & string

/** What to add up, in the groups `by`: one group of all without it. */
export interface Summary<F, N, Json, B extends F, S extends N, A extends N, L extends N, H extends N>
  extends Matching<F, Json> {
  by?: B[]
  sum?: S[]
  avg?: A[]
  min?: L[]
  max?: H[]
  sort?: {
    field: "count" | B | `sum.${S & string}` | `avg.${A & string}` | `min.${L & string}` | `max.${H & string}`
    desc?: boolean
  }
  limit?: bigint | number
}

/** What there is of `M` with the same `by`. A sum is null where there is nothing to add up. */
export interface Group<M, B extends keyof M, S extends string, A extends string, L extends string, H extends string> {
  by: Pick<M, B>
  count: bigint
  sum: Record<S, bigint | null>
  avg: Record<A, number | null>
  min: Record<L, bigint | null>
  max: Record<H, bigint | null>
}

/** A model that counts its writes takes the revision you read with each change. */
export type Counted = [revision: bigint]
/** A model without a `@revision` takes none. A caller's `revision` is Atom's own. */
export type Uncounted = []

/**
 * The records of a model, as the caller may read and write them. `Json` names
 * its fields of JSON, and `Kinds` those that only say what kind of caller
 * another field names: neither is sorted on.
 */
export interface Records<
  M,
  New,
  Values,
  Revision extends Counted | Uncounted,
  Sets extends string,
  Json = never,
  Kinds = never,
> {
  /** The record. One that is not there, or not the caller's to read, ends the operation. */
  get(id: Id): Promise<M>
  list(of?: List<Exclude<keyof M & string, Json | Kinds>, Json>): Promise<M[]>
  /** Whether there is any that the caller may read. It stops at the first. */
  exists(of?: Matching<Exclude<keyof M & string, Json | Kinds>, Json>): Promise<boolean>
  /**
   * How many the caller may read, with what the operation wrote. What is hidden from the caller is
   * not counted: for a limit over all records, keep the number in one that the operation writes.
   */
  count(of?: Matching<Exclude<keyof M & string, Json | Kinds>, Json>): Promise<bigint>
  /** Those the caller may read, in groups: how many of each, and the sums, averages and ends asked for. */
  summary<
    B extends Exclude<keyof M & string, Json | Kinds> = never,
    S extends Numbers<M> = never,
    A extends Numbers<M> = never,
    L extends Numbers<M> = never,
    H extends Numbers<M> = never,
  >(
    of?: Summary<Exclude<keyof M & string, Json | Kinds>, Numbers<M>, Json, B, S, A, L, H>,
  ): Promise<Group<M, B, S, A, L, H>[]>
  /**
   * Hold the record until the operation ends. When two hold the same one at once, the second runs
   * again after the first, on what that left: for a limit over several records, such as three loans
   * for each member. It keeps out nobody who does not hold it too. Callers may hold what they may
   * read, and themselves. One that is not there ends the operation.
   */
  hold(id: Id): Promise<void>
  /** Its id. */
  create(values: New): Promise<Id>
  update(id: Id, values: Values, ...revision: Revision): Promise<void>
  delete(id: Id, ...revision: Revision): Promise<void>
  addMember(id: Id, field: Sets, member: Id, ...revision: Revision): Promise<void>
  removeMember(id: Id, field: Sets, member: Id, ...revision: Revision): Promise<void>
}

/**
 * The jobs that proton.toml declares. One starts on the operation's own record, or one it read or
 * wrote, and runs after the operation: not at all if nothing of that lasts. A record has one job of
 * a name: to start it again is to move it.
 */
export interface Jobs {
  /** Run `job` on the record as soon as the operation has ended. */
  enqueue(job: Job, id: Id): Promise<void>
  /** Run `job` on the record at this time, in seconds since 1970. */
  schedule(job: Job, id: Id, at: bigint | number): Promise<void>
}

export interface Context {
  db: Db
  /** The record the operation was called on. */
  target: Id
  caller: { id: Id }
  tenant: Id | null
  /** `Item.reserve` */
  operation: string
  /** The time of this run, in seconds since 1970. */
  now: bigint
  jobs: Jobs
  /** What the environment says of `[settings]` in proton.toml. No secrets. */
  settings: Settings
  /** Say no: the caller reads why, and nothing of the operation lasts. */
  fail(why: string): never
}

/**
 * The code of an operation. It answers with the `result` that proton.toml declares. A record in it
 * is one that the code read or wrote, by its id.
 */
export type Operation<Name extends keyof Operations> = (
  context: Context,
  input: Operations[Name],
) => Promise<Results[Name]>

declare global {
  /** To Atom's log. */
  const console: { log(...of: unknown[]): void; error(...of: unknown[]): void }
}
"#;

/// The types of the operations of an app, of their settings and of its jobs, as
/// `operations/atom.d.ts`.
pub fn types(
    schema: &Schema,
    operations: &[Operation],
    settings: &[Setting],
    jobs: &[Job],
) -> String {
    let mut out = String::from(HEAD);
    out.push_str("\n/** What each operation takes. */\nexport interface Operations {\n");
    for of in operations {
        let _ = writeln!(out, "  {:?}: {}", of.name, fields(&of.input));
    }
    out.push_str("}\n\n/** What each operation answers with. */\nexport interface Results {\n");
    for of in operations {
        let ty = match &of.result {
            Answer::One(ty) => written(ty),
            Answer::Fields(all) => fields(all),
        };
        let _ = writeln!(out, "  {:?}: {ty}", of.name);
    }
    out.push_str("}\n\n/** The settings proton.toml declares. */\nexport interface Settings {\n");
    for of in settings {
        let _ = writeln!(out, "  readonly {}: {}", of.name, written(&of.ty));
    }
    let jobs: Vec<String> = jobs.iter().map(|of| of.name.clone()).collect();
    let _ = writeln!(
        out,
        "}}\n\n/** The jobs proton.toml declares. */\nexport type Job = {}",
        one_of(&jobs)
    );
    out.push_str("\nexport interface Db {\n");
    let shapes = shapes(schema);
    for s in &shapes {
        let name = &s.model.name;
        let sets: Vec<String> = s.sets.iter().map(|(field, _)| field.to_string()).collect();
        let new = match s.create {
            // Made through Atom's own API.
            None => "never".into(),
            Some(_) => format!("New{name}"),
        };
        let named = |of: fn(&Value) -> bool| {
            let fields = s.record.iter().filter(|v| of(v));
            fields.map(|v| v.name.clone()).collect::<Vec<_>>()
        };
        let json = named(|v| !v.kind.compares());
        let kinds = named(|v| v.of.is_some());
        // The two that few models have are left out where they are empty.
        let revision = match s.model.revision() {
            Some(_) => "Counted",
            None => "Uncounted",
        };
        let mut fields = vec![revision.into(), one_of(&sets)];
        if !(json.is_empty() && kinds.is_empty()) {
            fields.push(one_of(&json));
        }
        if !kinds.is_empty() {
            fields.push(one_of(&kinds));
        }
        let fields = fields.join(", ");
        let _ = writeln!(
            out,
            "  {name}: Records<{name}, {new}, {name}Values, {fields}>"
        );
    }
    out.push_str("}\n");
    for s in shapes {
        let name = &s.model.name;
        interface(&mut out, name, "  id: Id\n", &s.record);
        if let Some(create) = &s.create {
            interface(&mut out, &format!("New{name}"), "", create);
        }
        interface(&mut out, &format!("{name}Values"), "", &s.update);
    }
    out
}

/// An object of these values, inside another.
fn fields(all: &BTreeMap<String, Input>) -> String {
    let mut out = String::from("{\n");
    for (name, of) in all {
        let ty = written(&of.ty);
        let _ = match of.optional {
            true => writeln!(out, "    {name}?: {ty} | null"),
            false => writeln!(out, "    {name}: {ty}"),
        };
    }
    out + "  }"
}

fn written(ty: &InputType) -> String {
    match ty {
        InputType::Long => "bigint".into(),
        InputType::String => "string".into(),
        InputType::Bool => "boolean".into(),
        InputType::Enum { values, .. } => one_of(values),
        InputType::Record { .. } => "Id".into(),
    }
}

fn one_of(values: &[String]) -> String {
    let values: Vec<String> = values.iter().map(|v| format!("{v:?}")).collect();
    match values.is_empty() {
        true => "never".into(),
        false => values.join(" | "),
    }
}

fn interface(out: &mut String, name: &str, first: &str, values: &[Value]) {
    let _ = write!(out, "\nexport interface {name} {{\n{first}");
    for v in values {
        let ty = match v.kind {
            Kind::Text | Kind::Caller => "string".into(),
            Kind::Number { .. } | Kind::Time if v.adds => "Change".into(),
            Kind::Number { .. } | Kind::Time => "bigint".into(),
            Kind::Bool => "boolean".into(),
            Kind::OneOf(_, values) => one_of(values),
            Kind::Id(_) => "Id".into(),
            Kind::Json => "unknown".into(),
            Kind::Roles => "string[]".into(),
        };
        let optional = if v.optional { "?" } else { "" };
        let null = if v.null { " | null" } else { "" };
        let _ = writeln!(out, "  {}{optional}: {ty}{null}", v.name);
    }
    out.push_str("}\n");
}

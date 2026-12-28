//! The types an app's operations are written against, from its schema.

use std::fmt::Write;

use proton_core::api::{shapes, Kind, Value};
use proton_core::operations::{InputType, Operation};
use proton_core::schema::Schema;
use proton_core::settings::Setting;

/// Where [`types`] go in the project.
pub const TYPES_FILE: &str = "operations/atom.d.ts";

const HEAD: &str = r#"// What Atom gives the operations of this app. Written from the schema and
// proton.toml by `proton check`: do not edit it.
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

export interface List<F, Json = never> {
  /** All of them hold. */
  filters?: (Filter<F> | Present<Json>)[]
  sort?: { field: F; desc?: boolean }
  /** At most 1000; 50 without it. */
  limit?: bigint | number
  /** Where the page before ended: its last record's value of the sort, and id. */
  after?: { sort?: string | bigint | boolean | null; id: Id }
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
  /** What the environment says of `[settings]` in proton.toml. No secrets. */
  settings: Settings
  /** Say no: the caller reads why, and nothing of the operation lasts. */
  fail(why: string): never
}

/** The code of an operation. It answers with the id of the record that proton.toml names as `result`. */
export type Operation<Name extends keyof Operations> = (
  context: Context,
  input: Operations[Name],
) => Promise<Id>

declare global {
  /** To Atom's log. */
  const console: { log(...of: unknown[]): void; error(...of: unknown[]): void }
}
"#;

/// The types of the operations of an app and of their settings, as `operations/atom.d.ts`.
pub fn types(schema: &Schema, operations: &[Operation], settings: &[Setting]) -> String {
    let mut out = String::from(HEAD);
    out.push_str("\n/** What each operation takes. */\nexport interface Operations {\n");
    for of in operations {
        let _ = writeln!(out, "  {:?}: {{", of.name);
        for (name, input) in &of.input {
            let ty = written(&input.ty);
            let _ = match input.optional {
                true => writeln!(out, "    {name}?: {ty} | null"),
                false => writeln!(out, "    {name}: {ty}"),
            };
        }
        out.push_str("  }\n");
    }
    out.push_str("}\n\n/** The settings proton.toml declares. */\nexport interface Settings {\n");
    for of in settings {
        let _ = writeln!(out, "  readonly {}: {}", of.name, written(&of.ty));
    }
    out.push_str("}\n\nexport interface Db {\n");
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

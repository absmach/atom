//! The types an app's operations are written against, from its schema.

use std::fmt::Write;

use proton_core::operations::{InputType, Operation};
use proton_core::policy::FieldAction;
use proton_core::schema::{Field, FieldType, Model, Origin, Scalar, Schema, Scope, Stamp};
use proton_core::write::{atoms_own, kept};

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

export interface Filter<M> {
  field: keyof M & string
  op: "eq" | "ne" | "lt" | "le" | "gt" | "ge" | "in" | "is_null" | "not_null"
  value?: string | bigint | boolean
  /** For `in`. */
  values?: (string | bigint | boolean)[]
}

export interface List<M> {
  /** All of them hold. */
  filters?: Filter<M>[]
  sort?: { field: keyof M & string; desc?: boolean }
  /** At most 1000; 50 without it. */
  limit?: bigint | number
  /** Where the page before ended: its last record's value of the sort, and id. */
  after?: { sort?: string | bigint | boolean | null; id: Id }
}

/** The records of a model, as the caller may read and write them. */
export interface Records<M, New, Values, Sets extends string> {
  /** The record. One that is not there, or not the caller's to read, ends the operation. */
  get(id: Id): Promise<M>
  list(of?: List<M>): Promise<M[]>
  /** Its id. */
  create(values: New): Promise<Id>
  /** With the revision it was read at, for a model that keeps one. */
  update(id: Id, values: Values, revision?: bigint): Promise<void>
  delete(id: Id, revision?: bigint): Promise<void>
  addMember(id: Id, field: Sets, member: Id): Promise<void>
  removeMember(id: Id, field: Sets, member: Id): Promise<void>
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

/// The types of the operations of an app, as `operations/atom.d.ts`.
pub fn types(schema: &Schema, operations: &[Operation]) -> String {
    let mut out = String::from(HEAD);
    let models: Vec<&Model> = (schema.models.values())
        .filter(|m| {
            !m.join && !m.membership && m.origin != Origin::Generated && m.name != "Platform"
        })
        .collect();
    out.push_str("\n/** What each operation takes. */\nexport interface Operations {\n");
    for of in operations {
        let _ = writeln!(out, "  {:?}: {{", of.name);
        for (name, input) in &of.input {
            let ty = match &input.ty {
                InputType::Long => "bigint".into(),
                InputType::String => "string".into(),
                InputType::Bool => "boolean".into(),
                InputType::Enum { values, .. } => one_of(values),
                InputType::Record { .. } => "Id".into(),
            };
            let _ = match input.optional {
                true => writeln!(out, "    {name}?: {ty} | null"),
                false => writeln!(out, "    {name}: {ty}"),
            };
        }
        out.push_str("  }\n");
    }
    out.push_str("}\n\nexport interface Db {\n");
    for m in &models {
        let name = &m.name;
        let sets: Vec<String> = (m.fields.values())
            .filter(|f| matches!(f.ty, FieldType::Many { .. }))
            .map(|f| f.name.clone())
            .collect();
        let sets = match sets.is_empty() {
            true => "never".into(),
            false => one_of(&sets),
        };
        let new = match atoms_own(schema, m) {
            // Made through Atom's own API.
            true => "never".into(),
            false => format!("New{name}"),
        };
        let _ = writeln!(
            out,
            "  {name}: Records<{name}, {new}, {name}Values, {sets}>"
        );
    }
    out.push_str("}\n");
    for m in models {
        model(schema, m, &mut out);
    }
    out
}

fn one_of(values: &[String]) -> String {
    let values: Vec<String> = values.iter().map(|v| format!("{v:?}")).collect();
    values.join(" | ")
}

fn model(schema: &Schema, m: &Model, out: &mut String) {
    let ty = |f: &Field| -> Option<String> {
        Some(match &f.ty {
            FieldType::Scalar { scalar } => match scalar {
                Scalar::Int
                | Scalar::BigInt
                | Scalar::Money
                | Scalar::Timestamp
                | Scalar::Duration => "bigint".into(),
                Scalar::Bool => "boolean".into(),
                Scalar::Text | Scalar::Date => "string".into(),
                Scalar::Uuid => "Id".into(),
                Scalar::Json => "unknown".into(),
            },
            FieldType::Enum { values, .. } => one_of(values),
            FieldType::Ref { .. } | FieldType::PrincipalRef => "Id".into(),
            FieldType::Roles => "string[]".into(),
            // A set, which `addMember` changes.
            FieldType::Many { .. } => return None,
        })
    };
    let _ = write!(out, "\nexport interface {} {{\n  id: Id\n", m.name);
    for f in m.fields.values() {
        let Some(ty) = ty(f) else { continue };
        // One the caller may not read is null too.
        let masked = m.access.field(&f.name, FieldAction::Read).is_some();
        let null = if f.optional || masked { " | null" } else { "" };
        let _ = writeln!(out, "  {}: {ty}{null}", f.name);
    }
    out.push_str("}\n");
    let written = |f: &&Field| {
        f.stamp.is_none()
            && !kept(schema, m, f)
            && !matches!(&m.scope, Scope::Tenant { field } if *field == f.name)
    };
    if !atoms_own(schema, m) {
        let _ = writeln!(out, "\nexport interface New{} {{", m.name);
        for f in m.fields.values().filter(written) {
            let Some(ty) = ty(f) else { continue };
            let _ = match (f.optional, f.implicit || f.default.is_some()) {
                (true, _) => writeln!(out, "  {}?: {ty} | null", f.name),
                (false, true) => writeln!(out, "  {}?: {ty}", f.name),
                (false, false) => writeln!(out, "  {}: {ty}", f.name),
            };
        }
        out.push_str("}\n");
    }
    let _ = writeln!(out, "\nexport interface {}Values {{", m.name);
    for f in m.fields.values().filter(written) {
        let Some(ty) = ty(f) else { continue };
        let ty = if ty == "bigint" { "Change".into() } else { ty };
        let null = if f.optional { " | null" } else { "" };
        let _ = writeln!(out, "  {}?: {ty}{null}", f.name);
    }
    out.push_str("}\n");
    // The type of a stamp is there to read: `@revision version` is a number.
    debug_assert!(m
        .fields
        .values()
        .all(|f| f.stamp != Some(Stamp::Revision) || ty(f).is_some()));
}

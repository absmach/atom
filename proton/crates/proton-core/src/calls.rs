//! Calls to an app's operations, as its tests make them (`access.tests.toml`):
//!
//! ```toml
//! [[call]]
//! caller = "human:11"
//! tenant = 1
//! operation = "Item.reserve"
//! id = 100
//! input = { quantity = 2 }
//! expect = "done"
//! result = { remaining = 8 }
//! after = [{ model = "Item", id = 100, has = { stock = 8 } }]
//! ```
//!
//! A call that is refused expects its status, and may say in what words:
//! `expect = 409`, `says = "only 3 left"`. Atom runs them, each on the records
//! of the tests as they are, and keeps nothing: Proton has no second runtime
//! that could disagree with the real one.

use crate::diag::{closest, Diagnostic};
use crate::eval::{parse_principal, Val};
use crate::operations::{Answer, InputType, Operation};
use crate::schema::{FieldType, Model, Schema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

/// The file they are in.
const FILE: &str = "access.tests.toml";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub caller: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<i64>,
    pub operation: String,
    /// The record it is called on.
    pub id: i64,
    /// As `proton.toml` declares it, with a record as its id of the tests.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub input: Map<String, Json>,
    pub expect: Expect,
    /// Words that the refusal has in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub says: Option<String>,
    /// What it answers with: some of the fields, or the one value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Json>,
    /// Records there are, or are not, once it is done.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<After>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Platform roles the caller holds, outside any tenant.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platform_roles: Vec<String>,
}

/// What a call is to end in: the status that REST answers with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Expect {
    Done,
    #[serde(untagged)]
    Status(u16),
}

impl std::fmt::Display for Expect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Done => f.write_str("done"),
            Self::Status(n) => write!(f, "{n}"),
        }
    }
}

/// A record there is after the call; with `gone`, one there is not.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct After {
    pub model: String,
    /// Without it, any record that has the values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub has: Map<String, Json>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

/// What became of one call.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CallResult {
    pub call: Call,
    /// `done`, or the status and the words of the refusal.
    pub answer: String,
    /// What is not as the test says; nothing when it passes.
    pub wrong: Vec<String>,
}

impl CallResult {
    pub fn passed(&self) -> bool {
        self.wrong.is_empty()
    }
}

/// The id that record `id` of the tests and the seeds has in a database of Atom.
pub fn uuid(id: i64) -> String {
    let low = (id as u64) & 0xffff_ffff_ffff;
    format!("00000000-0000-4000-8000-{low:012x}")
}

/// The calls that the tests in `text` make to `operations`. Ids become those of
/// the database, in the input and in what the records have.
pub fn parse(
    schema: &Schema,
    operations: &[Operation],
    text: &str,
) -> Result<Vec<Call>, Vec<Diagnostic>> {
    // What is no TOML is said where the cases are read.
    let Ok(t) = text.parse::<toml::Table>() else {
        return Ok(Vec::new());
    };
    let (mut calls, mut wrong) = (Vec::new(), Vec::new());
    let all = t.get("call").and_then(toml::Value::as_array);
    for (i, call) in all.into_iter().flatten().enumerate() {
        match (call.clone().try_into::<Call>())
            .map_err(|e| Diagnostic::new("P0413", e.message().to_string()))
            .and_then(|call| resolved(schema, operations, call))
        {
            Ok(call) => calls.push(call),
            Err(d) => wrong.push(d.in_file(FILE).at(format!("call[{i}]"))),
        }
    }
    match wrong.is_empty() {
        true => Ok(calls),
        false => Err(wrong),
    }
}

fn resolved(schema: &Schema, operations: &[Operation], mut call: Call) -> Result<Call, Diagnostic> {
    let wrong = |why: String| Diagnostic::new("P0413", why);
    let Some(of) = operations.iter().find(|of| of.name == call.operation) else {
        let d = wrong(format!("there is no operation `{}`", call.operation));
        let names = operations.iter().map(|of| of.name.as_str());
        return Err(match closest(&call.operation, names) {
            Some(near) => d.help(format!("did you mean `{near}`?")),
            None => d.help("declare it in proton.toml"),
        });
    };
    if of.outside.is_some() {
        return Err(wrong(format!(
            "`{}` is a function, which calls other services",
            of.name
        ))
        .help(
            "call the operations that it writes through, and ask for the function in a [[case]]",
        ));
    }
    if parse_principal(schema, &call.caller).is_none() {
        return Err(wrong(format!("`{}` is no caller", call.caller))
            .help("name one of the fixtures by its kind and id: \"human:11\""));
    }
    let refused = match call.expect {
        Expect::Done => false,
        Expect::Status(400 | 403 | 404 | 409) => true,
        Expect::Status(n) => {
            return Err(wrong(format!("an operation does not answer {n}"))
                .help("expect \"done\", 400, 403, 404 or 409"))
        }
    };
    if refused && !(call.after.is_empty() && call.result.is_none()) {
        return Err(wrong(
            "a call that is refused changes nothing: leave out `after` and `result`".into(),
        ));
    }
    if !refused && call.says.is_some() {
        return Err(wrong(
            "`says` is of a refusal, and this call is done".into(),
        ));
    }
    for (name, value) in &mut call.input {
        if let Some(input) = of.input.get(name) {
            named(&input.ty, value);
        }
    }
    if let Some(result) = &mut call.result {
        answered(&of.result, result).map_err(|why| wrong(format!("the result: {why}")))?;
    }
    for after in &mut call.after {
        let Some(m) = schema.models.get(&after.model) else {
            return Err(wrong(format!("unknown model `{}`", after.model)));
        };
        if after.id.is_none() && after.has.is_empty() {
            return Err(wrong(format!(
                "which {}? `after` takes an id, or what the record `has`",
                m.name
            )));
        }
        for (name, value) in &mut after.has {
            *value = stored(schema, m, name, value).map_err(wrong)?;
        }
    }
    Ok(call)
}

/// Give a record of the tests, in a `value` of type `ty`, its id of the database.
fn named(ty: &InputType, value: &mut Json) {
    if let (Some(_), Some(id)) = (ty.model(), value.as_i64()) {
        *value = uuid(id).into();
    }
}

/// `result` as an operation that declares `of` gives it, or why none does.
fn answered(of: &Answer, result: &mut Json) -> Result<(), String> {
    match (of, result) {
        (Answer::One(ty), value) => {
            named(ty, value);
            of.check(value)
        }
        (Answer::Fields(fields), Json::Object(some)) => {
            for (name, value) in some {
                let of = (fields.get(name)).ok_or_else(|| format!("it has no `{name}`"))?;
                named(&of.ty, value);
                if !of.ty.holds(value) {
                    return Err(format!("`{name}` is {}", of.ty.takes()));
                }
            }
            Ok(())
        }
        (Answer::Fields(_), _) => Err("give some of its fields: { total = 1 }".into()),
    }
}

/// `value` as a record of the database has it in `field`.
fn stored(schema: &Schema, m: &Model, field: &str, value: &Json) -> Result<Json, String> {
    let of = (m.fields.get(field)).ok_or_else(|| format!("`{}` has no field `{field}`", m.name))?;
    if matches!(of.ty, FieldType::Many { .. }) {
        return Err(format!(
            "`{field}` is a set: ask for the records that link the two, or leave it out"
        ));
    }
    let bad = || format!("bad value for `{field}`");
    let toml = toml::Value::try_from(value).map_err(|_| bad())?;
    Ok(
        match crate::cases::value(schema, &of.ty, &toml).ok_or_else(bad)? {
            Val::Int(id) if matches!(of.ty, FieldType::Ref { .. }) => uuid(id).into(),
            _ if matches!(of.ty, FieldType::Ref { .. }) => return Err(bad()),
            Val::Ent(e) => uuid(e.id).into(),
            _ => value.clone(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{compile_for, Runtime, Source};

    fn shop() -> (Schema, Vec<Operation>) {
        let source = |name: &str, text: &str| Source {
            name: name.into(),
            text: text.into(),
        };
        let schema = compile_for(
            &[
                source(
                    "schema/app.cedarschema",
                    "@tenant entity Shop { admin: Role };\n\
                     entity Item in [Shop] { shop: Shop, stock: Long };\n\
                     entity Hold in [Shop] { shop: Shop, item: Item, who: Human };\n\
                     action reserve appliesTo { principal: [Human], resource: [Item] };",
                ),
                source(
                    "schema/app.cedar",
                    "permit (principal, action == Action::\"reserve\", resource is Item);",
                ),
            ],
            Runtime::Atom,
        );
        let schema = schema
            .schema
            .unwrap_or_else(|| panic!("{:?}", schema.diagnostics));
        let toml = "[operations.\"Item.reserve\"]\nresult = { hold = \"Hold\", left = \"Long\" }\n\
                    input = { other = \"Item\", n = \"Long\" }\nhandler = \"native:reserve\"\n";
        let operations = crate::operations::parse(&schema, toml).unwrap();
        (schema, operations)
    }

    const CALL: &str = "[[call]]\ncaller = \"human:11\"\ntenant = 1\n\
                        operation = \"Item.reserve\"\nid = 100\n";

    #[test]
    fn records_are_named_by_the_ids_of_the_tests() {
        let (schema, operations) = shop();
        let text = format!(
            "{CALL}input = {{ other = 101, n = 101 }}\nexpect = \"done\"\n\
             result = {{ hold = 9 }}\nafter = [\n\
             {{ model = \"Item\", id = 100, has = {{ stock = 8 }} }},\n\
             {{ model = \"Hold\", has = {{ item = 100, who = 11 }} }},\n\
             {{ model = \"Hold\", id = 7, gone = true }}]\n"
        );
        let calls = parse(&schema, &operations, &text).unwrap();
        let json = serde_json::to_value(&calls[0]).unwrap();
        assert_eq!(
            json["input"]["other"],
            "00000000-0000-4000-8000-000000000065"
        );
        assert_eq!(json["input"]["n"], 101);
        assert_eq!(json["result"]["hold"], uuid(9));
        assert_eq!(json["after"][1]["has"]["item"], uuid(100));
        assert_eq!(json["after"][1]["has"]["who"], uuid(11));
        assert_eq!(json["expect"], "done");
        // What one program prints the other reads.
        let back: Call = serde_json::from_value(json).unwrap();
        assert_eq!(back.expect, Expect::Done);
    }

    #[test]
    fn a_call_that_cannot_be_is_told_why() {
        let (schema, operations) = shop();
        let told = |more: &str| {
            let d = parse(&schema, &operations, &format!("{CALL}{more}")).unwrap_err();
            format!("{} {}", d[0].message, d[0].help.clone().unwrap_or_default())
        };
        for (more, says) in [
            ("", "missing field `expect`"),
            ("expect = 500", "400, 403, 404 or 409"),
            (
                "expect = 409\nafter = [{ model = \"Item\", id = 1 }]",
                "changes nothing",
            ),
            ("expect = \"done\"\nsays = \"no\"", "of a refusal"),
            ("expect = 400\nresult = { left = 1 }", "changes nothing"),
            ("expect = \"done\"\nresult = { lef = 1 }", "no `lef`"),
            (
                "expect = \"done\"\nresult = { left = \"1\" }",
                "`left` is a whole number",
            ),
            (
                "expect = \"done\"\nafter = [{ model = \"Item\" }]",
                "which Item?",
            ),
            (
                "expect = \"done\"\nafter = [{ model = \"Item\", id = 1, has = { stok = 1 } }]",
                "no field `stok`",
            ),
            (
                "expect = \"done\"\nquantity = 1",
                "unknown field `quantity`",
            ),
        ] {
            assert!(told(more).contains(says), "{more}: {}", told(more));
        }
        let other = CALL.replace("Item.reserve", "Item.reserv");
        let d = parse(&schema, &operations, &format!("{other}expect = 400")).unwrap_err();
        assert_eq!(d[0].help.as_deref(), Some("did you mean `Item.reserve`?"));
    }
}

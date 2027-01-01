use super::*;
use proton_core::schema::{compile_for, Runtime, Schema, Source};

const MODEL: &str = r#"
@tenant entity Shop { name: String, @creator admin: Role, customer: Role };
entity Item in [Shop] {
  shop: Shop, @revision version: Long, price: Long, stock: Long, cost?: Long, size: Size, fans: Set<Human>,
};
entity Size enum ["small", "large"];
entity Order in [Shop] { shop: Shop, item: Item, @default("new") state: String };
action "reserve" appliesTo { principal: [Human], resource: [Item] };
"#;
const RULES: &str = r#"
permit (principal, action in [Action::"read", Action::"reserve"], resource is Item)
when { principal in resource.shop.customer };
permit (principal, action == Action::"read.cost", resource is Item)
when { principal in resource.shop.admin };
"#;
const SETTINGS: &str = r#"
[operations."Item.reserve"]
input = { quantity = "Long", "size?" = "Size" }
result = "Order"
handler = "operations/reserve.ts#reserve"
"#;

fn project() -> (Schema, Vec<Operation>) {
    let source = |name: &str, text: &str| Source {
        name: name.into(),
        text: text.into(),
    };
    let sources = [source("a.cedarschema", MODEL), source("a.cedar", RULES)];
    let made = compile_for(&sources, Runtime::Atom);
    let schema = made
        .schema
        .unwrap_or_else(|| panic!("{:?}", made.diagnostics));
    let operations = proton_core::operations::parse(&schema, SETTINGS).expect("operations");
    (schema, operations)
}

/// The scripts in `files`, made ready.
fn ready(name: &str, files: &[(&str, &str)]) -> Result<Scripts, Vec<Diagnostic>> {
    let dir = std::env::temp_dir().join(format!("proton-script-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (file, text) in files {
        let at = dir.join(file);
        std::fs::create_dir_all(at.parent().expect("folder")).expect("folder");
        std::fs::write(at, text).expect("file");
    }
    let done = prepare(&dir, &project().1, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    done
}

#[test]
fn types_go_and_what_runs_stays() {
    let made = ready(
        "good",
        &[
            (
                "operations/reserve.ts",
                r#"import type { Operation } from "./atom"
import { total, type Price } from "./shared/price"

interface Line { price: Price }

export const reserve: Operation<"Item.reserve"> = async ({ db, target }, input) => {
  const item = (await db.Item.get(target)) as Line
  return db.Order.create({ item: target, total: total(item.price, input.quantity!) })
}
"#,
            ),
            (
                "operations/shared/price.ts",
                "export type Price = bigint\nexport function total(price: Price, of: bigint): Price { return price * of }\n",
            ),
        ],
    )
    .expect("ready");
    let reserve = &made["operations/reserve.ts"];
    for gone in ["Operation", "interface", " as ", "./atom", "Price"] {
        assert!(!reserve.code.contains(gone), "{gone}: {}", reserve.code);
    }
    assert_eq!(
        reserve.imports["./shared/price"],
        "operations/shared/price.ts"
    );
    assert!(made["operations/shared/price.ts"]
        .code
        .contains("price * of"));
    // A place in what runs is one in what was written.
    let line = 1 + reserve
        .code
        .lines()
        .position(|l| l.contains("db.Order.create"))
        .unwrap() as u32;
    assert_eq!(reserve.original(line, 9).0, 8);
}

#[test]
fn what_cannot_run_says_where_and_why() {
    let code = |text: &str| {
        let d = ready("bad", &[("operations/reserve.ts", text)])
            .expect_err("refused")
            .remove(0);
        (d.code, d.path.unwrap_or_default(), d.message)
    };
    let (is, at, _) = code("export const a = 1\nexport const reserve = async ( => {}\n");
    assert_eq!((is, at.starts_with("line 2")), ("P0194", true), "{at}");
    assert_eq!(
        code("const a = 1; const a = 2; export function reserve() {}").0,
        "P0194"
    );
    assert_eq!(code("export function resrve() {}").0, "P0195");
    for (text, what) in [
        ("export const reserve = 42", "a number"),
        ("export const reserve = (`x`)", "text"),
        ("export const reserve = { run: async () => 1 }", "an object"),
        ("export class reserve {}", "a class"),
        ("const it = [1]\nexport { it as reserve }", "an array"),
        (
            "const all = { it: 1n }\nexport const reserve = all.it",
            "a number",
        ),
        ("export let reserve = undefined", "undefined"),
        (
            "export const reserve = 42 as unknown as () => string",
            "a number",
        ),
    ] {
        let wanted = format!("`Item.reserve`: `reserve` is {what} and no function");
        let (is, _, says) = code(text);
        assert_eq!((is, says), ("P0195", wanted), "{text}");
    }
    // The place is the one in the file, not in what runs.
    let thrown = "interface A {\n  a: string\n}\nconst of: A | undefined = undefined\nexport const reserve = (of as any).a.b";
    let (is, _, says) = code(thrown);
    assert_eq!(is, "P0194");
    assert!(says.contains("operations/reserve.ts:5:"), "{says}");
    let (_, _, says) = code("await new Promise(() => {})\nexport const reserve = async () => 1");
    assert!(says.contains("does not load"), "{says}");
    let (is, at, says) = code("import fs from \"node:fs\"\nexport function reserve() { fs.x() }");
    assert_eq!((is, at.starts_with("line 1")), ("P0196", true), "{says}");
    assert_eq!(
        code("import { a } from \"../../secret\"\nexport function reserve() { a() }").0,
        "P0196"
    );
    assert_eq!(
        code("export async function reserve() { await import(\"./x\") }").0,
        "P0196"
    );
    assert_eq!(ready("none", &[]).expect_err("no file")[0].code, "P0194");
}

/// However it comes to export the name, the engine says what it is.
#[test]
fn what_a_script_exports_of_another_is_looked_at_too() {
    let told = |text: &str, other: &'static str| {
        let all = [
            ("operations/reserve.ts", text),
            ("operations/other.ts", other),
        ];
        ready("other", &all)
            .err()
            .map_or(String::new(), |d| d[0].message.clone())
    };
    let star = "export * from \"./other\"";
    let (number, function) = (
        "export const reserve = 42",
        "export async function reserve() {}",
    );
    let is_none = "`Item.reserve`: `reserve` is a number and no function";
    let lacks = "`Item.reserve`: operations/reserve.ts exports no `reserve`";
    for (text, other, says) in [
        (star, function, ""),
        (star, number, is_none),
        (star, "export const it = 1", lacks),
        (&format!("{number}\n{star}"), function, is_none),
        (&format!("{function}\n{star}"), number, ""),
        ("export { reserve } from \"./other\"", number, is_none),
        ("export { reserve } from \"./other\"", function, ""),
        (
            "import { reserve } from \"./other\"\nexport { reserve }",
            number,
            is_none,
        ),
        (
            "export { it as reserve } from \"./other\"",
            "export const it = 1",
            is_none,
        ),
        (
            "import * as all from \"./other\"\nexport const reserve = all.reserve",
            number,
            is_none,
        ),
        (
            "export * as reserve from \"./other\"",
            function,
            "`Item.reserve`: `reserve` is an object and no function",
        ),
    ] {
        assert_eq!(told(text, other), says, "{text}, of {other}");
    }
    let gone = told("export { reserve } from \"./other\"", "export const it = 1");
    assert!(gone.contains("does not load"), "{gone}");
}

#[test]
fn what_may_be_a_function_is_one() {
    for text in [
        "export async function reserve() {}",
        "const it = async () => 1\nexport { it as reserve }",
        "const make = () => async () => 1\nexport const reserve = make()",
        "export let reserve: any = 42\nreserve = async () => 1",
        "const all = { it: async () => 1 }\nexport const reserve = all.it",
        "export { it as reserve } from \"./it\"",
    ] {
        let it = ("operations/it.ts", "export const it = async () => 1");
        let made = ready("may", &[("operations/reserve.ts", text), it]);
        assert!(made.is_ok(), "{text}: {made:?}");
    }
}

#[test]
fn the_types_are_those_of_the_app() {
    let (schema, operations) = project();
    let text = "[settings]\nAPP_MOST = { type = \"Long\", default = 5 }\nAPP_OPEN = \"Bool\"";
    let settings = proton_core::settings::parse(Runtime::Atom, text).expect("settings");
    let text = types(&schema, &operations, &[], &settings, &[]);
    for line in [
        "export type Job = never\n",
        "  \"Item.reserve\": {\n    quantity: bigint\n    size?: \"small\" | \"large\" | null\n  }",
        "  Item: Records<Item, NewItem, ItemValues, Counted, \"fans\">",
        "  Shop: Records<Shop, never, ShopValues, Uncounted, never>",
        "export interface Settings {\n  readonly APP_MOST: bigint\n  readonly APP_OPEN: boolean\n}",
        "  version: bigint\n",
        "  cost: bigint | null\n",
        "  stock?: Change\n",
        "export interface NewOrder {\n  item: Id\n  state?: string\n}",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    // It is TypeScript.
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &text, SourceType::d_ts()).parse();
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
}

#[test]
fn a_function_has_its_own_types_and_secrets() {
    let (schema, _) = project();
    let text = r#"
[functions."Item.reserve"]
result = { url = "String" }
handler = "operations/pay.ts#pay"
secrets = ["APP_PAY_KEY", "APP_OTHER_KEY"]
"#;
    let all = proton_core::operations::parse(&schema, text).expect("a function");
    let out = types(&schema, &all, &[], &[], &[]);
    let has = |of: &str, text: &str| {
        let of = out.split(&format!("interface {of} {{\n")).nth(1);
        of.is_some_and(|of| of.split("\n}").next().unwrap_or_default().contains(text))
    };
    assert!(has("Functions", "\"Item.reserve\""), "{out}");
    assert!(!has("Operations", "Item.reserve"));
    assert!(has(
        "Secrets",
        "\"Item.reserve\": \"APP_PAY_KEY\" | \"APP_OTHER_KEY\""
    ));
    assert!(has("ReadDb", "Item: Reads<Item"));
    assert!(has("HookDb", "Order: Finds<Order, \"state\">"), "{out}");
}

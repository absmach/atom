use super::*;
use proton_core::schema::{compile_for, Runtime, Schema, Source};

const MODEL: &str = r#"
@tenant entity Shop { name: String, admin: Role, customer: Role };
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
    let done = prepare(&dir, &project().1);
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
            "export const reserve = 42 as unknown as () => string",
            "a number",
        ),
    ] {
        let (is, at, says) = code(text);
        assert_eq!((is, at.starts_with("line 1")), ("P0195", true), "{text}");
        let wanted = format!("`Item.reserve`: `reserve` is {what} and no function");
        assert_eq!(says, wanted, "{text}");
    }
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

/// `export *` adds another file's exports, and hides nothing of its own.
#[test]
fn what_a_script_exports_of_another_is_looked_at_too() {
    let other = |text: &'static str| ("operations/other.ts", text);
    let told = |text: &str, from: &'static str| {
        let all = [("operations/reserve.ts", text), other(from)];
        match ready("star", &all) {
            Ok(_) => String::new(),
            Err(mut d) => {
                let d = d.remove(0);
                assert_eq!(d.code, "P0195", "{d}");
                format!("{}: {}", d.file.unwrap_or_default(), d.message)
            }
        }
    };
    let star = "export * from \"./other\"";
    let handler = "export async function reserve() {}";
    let own = format!("export const reserve = 42\n{star}");
    let no_function = "`Item.reserve`: `reserve` is a number and no function";
    for from in ["export const it = 1", handler, star] {
        assert_eq!(
            told(&own, from),
            format!("operations/reserve.ts: {no_function}")
        );
    }
    assert_eq!(told(star, handler), "");
    assert_eq!(
        told(&format!("{handler}\n{star}"), "export const reserve = 1"),
        ""
    );
    let there = format!("operations/other.ts: {no_function}");
    assert_eq!(told(star, "export const reserve = 42"), there);
    let none = "operations/reserve.ts: `Item.reserve`: operations/reserve.ts exports no `reserve`";
    assert_eq!(told(star, "export const it = 1"), none);
    assert_eq!(
        told(
            &format!("{star} \nexport * as reserve2 from \"./other\""),
            "export {}"
        ),
        none
    );
}

/// What only running a script tells is not refused here.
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
    let text = types(&schema, &operations);
    for line in [
        "  \"Item.reserve\": {\n    quantity: bigint\n    size?: \"small\" | \"large\" | null\n  }",
        "  Item: Records<Item, NewItem, ItemValues, \"fans\">",
        "  Shop: Records<Shop, never, ShopValues, never>",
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

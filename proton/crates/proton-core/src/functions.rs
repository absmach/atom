//! What an app's code calls, and is called by, outside of Atom, as
//! `proton.toml` declares it:
//!
//! ```toml
//! [functions."Order.checkout"]      # called as an operation is
//! result = { url = "String" }
//! handler = "operations/checkout.ts#checkout"
//! hosts = ["api.pay.example"]
//! secrets = ["APP_PAY_KEY"]
//!
//! [hooks.payment]                   # called by another service
//! role = "shop-payments"
//! handler = "operations/payment.ts#heard"
//! hosts = ["api.pay.example"]
//! secrets = ["APP_PAY_KEY", "APP_PAY_WEBHOOK_KEY"]
//! ```
//!
//! A function is an [`Operation`](crate::operations::Operation) to its callers,
//! with an [`Outside`]: it has no transaction, reads as its caller and writes
//! through operations. This compiles what it may reach, and the hooks.

use serde::Serialize;
use toml::{Table, Value};

use crate::diag::Diagnostic;
use crate::operations::Handler;
use crate::schema::Schema;
use crate::settings::{self, Setting};
use crate::Runtime;

const FILE: &str = "proton.toml";

/// What code may use that is not of Atom. Without a word of it, nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Outside {
    /// The hosts it may send requests to: `api.pay.example`, with a port where
    /// that is not the usual one.
    pub hosts: Vec<String>,
    /// The environment variables with its secrets. No other code gets them.
    pub secrets: Vec<String>,
}

/// Code that another service calls, at `/app/hooks/<name>`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hook {
    pub name: String,
    /// The platform role of the service it runs as.
    pub role: String,
    pub handler: Handler,
    #[serde(flatten)]
    pub outside: Outside,
}

impl Outside {
    /// The keys of a declaration that are read here.
    pub(crate) const KEYS: [&'static str; 2] = ["hosts", "secrets"];

    pub(crate) fn parse(of: &Table) -> Result<Self, Diagnostic> {
        let bad = |message: String| Diagnostic::new("P0204", message);
        let all = |key: &str| -> Result<Vec<String>, Diagnostic> {
            let Some(all) = of.get(key) else {
                return Ok(Vec::new());
            };
            let all = (all.as_array()).and_then(|all| {
                let text = all.iter().map(|one| one.as_str().map(String::from));
                text.collect::<Option<Vec<_>>>()
            });
            all.ok_or_else(|| bad(format!("{key} is a list of texts")))
        };
        let out = Self {
            hosts: all("hosts")?,
            secrets: all("secrets")?,
        };
        if let Some(host) = out.hosts.iter().find(|host| !is_host(host)) {
            return Err(bad(format!("`{host}` is no host"))
                .help("as in \"api.pay.example\": no https://, no path and no *"));
        }
        if let Some(name) = out.secrets.iter().find(|name| !settings::is_name(name)) {
            return Err(bad(format!("`{name}` is no name for a secret"))
                .help("it is an environment variable that begins with APP_, as APP_PAY_KEY"));
        }
        Ok(out)
    }
}

/// Whether `text` is a host as a URL has it, with its port or without.
fn is_host(text: &str) -> bool {
    let (name, port) = match text.split_once(':') {
        Some((name, port)) => (name, port.parse::<u16>().is_ok_and(|n| n > 0)),
        None => (text, true),
    };
    let part = |part: &str| {
        !part.is_empty()
            && !part.starts_with('-')
            && !part.ends_with('-')
            && (part.chars()).all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    port && name.len() < 254 && name.split('.').all(part)
}

/// The role `of` names for the service that it runs as.
pub(crate) fn role<'a>(of: &'a Table, code: &'static str) -> Result<&'a str, Diagnostic> {
    let bad = |message: &str| Diagnostic::new(code, message);
    let role = of.get("role").and_then(Value::as_str).ok_or_else(|| {
        bad("role says as which platform role it runs").help("role = \"shop-jobs\"")
    })?;
    match role {
        "atom-admin" => Err(bad("the role atom-admin is for who keeps Atom")
            .help("give it a role of its own, and name that in the rules")),
        role => Ok(role),
    }
}

/// Whether `name` can be that of a job or a hook.
pub(crate) fn is_plain(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && (name.chars()).all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// The hooks `text`, a `proton.toml`, declares for `schema`, by name.
pub fn parse(schema: &Schema, text: &str) -> Result<Vec<Hook>, Vec<Diagnostic>> {
    let all: Table = match text.parse() {
        Ok(all) => all,
        // `operations::parse` says what is wrong with the file.
        Err(_) => return Ok(Vec::new()),
    };
    let bad = |message: &str| vec![Diagnostic::new("P0204", message).in_file(FILE).at("hooks")];
    let all = match all.get("hooks") {
        None => return Ok(Vec::new()),
        Some(_) if schema.runtime != Runtime::Atom => return Err(bad("hooks run on Atom")),
        Some(Value::Table(all)) => all,
        Some(_) => return Err(bad("hooks is a table: [hooks.payment]")),
    };
    let (mut out, mut wrong) = (Vec::new(), Vec::new());
    for (name, of) in all {
        match hook(schema, name, of) {
            Ok(of) => out.push(of),
            Err(d) => wrong.push(d.in_file(FILE).at(format!("hooks.{name}"))),
        }
    }
    match wrong.is_empty() {
        true => Ok(out),
        false => Err(wrong),
    }
}

fn hook(schema: &Schema, name: &str, of: &Value) -> Result<Hook, Diagnostic> {
    let bad = |message: String| Diagnostic::new("P0204", message);
    if !is_plain(name) {
        return Err(bad(format!("`{name}` is no name for a hook")).help("as in payment"));
    }
    let of = of
        .as_table()
        .ok_or_else(|| bad(format!("`{name}` is a table")))?;
    let keys = [&["role", "handler"][..], &Outside::KEYS].concat();
    if let Some(key) = of.keys().find(|k| !keys.contains(&k.as_str())) {
        return Err(
            bad(format!("a hook has no `{key}`")).help(format!("it has {}", keys.join(", ")))
        );
    }
    let role = role(of, "P0204")?;
    if !schema.platform_roles().contains(role) {
        return Err(
            Diagnostic::new("P0203", format!("no rule names the platform role `{role}`")).help(
                format!("permit (…) when {{ context.platform_roles.contains({role:?}) }};"),
            ),
        );
    }
    let handler = of.get("handler").and_then(Value::as_str);
    Ok(Hook {
        name: name.into(),
        role: role.into(),
        handler: (handler.and_then(Handler::script)).ok_or_else(|| {
            bad("handler says where the code is".into())
                .help(format!("handler = \"operations/{name}.ts#{name}\""))
        })?,
        outside: Outside::parse(of)?,
    })
}

/// A secret that is a setting too, which every operation reads.
pub fn told<'a>(
    settings: &'a [Setting],
    all: impl Iterator<Item = &'a Outside>,
) -> Option<Diagnostic> {
    let mut secrets = all.flat_map(|of| &of.secrets);
    let name = secrets.find(|name| settings.iter().any(|of| of.name == **name))?;
    let d = Diagnostic::new("P0204", format!("`{name}` is a secret and a setting"));
    Some(
        d.in_file(FILE)
            .at(format!("settings.{name}"))
            .help("every operation reads the settings: take it out of [settings]"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations;
    use crate::schema::{compile_for, Source};

    fn schema() -> Schema {
        let source = |name: &str, text: &str| Source {
            name: name.into(),
            text: text.into(),
        };
        let model = r#"
            @tenant entity Shop { name: String, @creator admin: Role };
            entity Order in [Shop] { shop: Shop, total: Long };
            action "checkout", "pay" appliesTo { principal: [Human, ServiceAccount], resource: [Order] };
        "#;
        let policies = r#"
            permit (principal, action in [Action::"checkout", Action::"pay"], resource is Order)
            when { principal in resource.shop.admin || context.platform_roles.contains("payments") };
        "#;
        let made = compile_for(
            &[source("a.cedarschema", model), source("a.cedar", policies)],
            Runtime::Atom,
        );
        made.schema
            .unwrap_or_else(|| panic!("{:?}", made.diagnostics))
    }

    const GOOD: &str = r#"
        [functions."Order.checkout"]
        result = { url = "String" }
        handler = "operations/pay.ts#checkout"
        hosts = ["api.pay.example", "localhost:9000"]
        secrets = ["APP_PAY_KEY"]
        [operations."Order.pay"]
        result = "Order"
        handler = "operations/pay.ts#pay"
        [hooks.payment]
        role = "payments"
        handler = "operations/pay.ts#heard"
        secrets = ["APP_PAY_WEBHOOK_KEY"]
    "#;

    #[test]
    fn a_function_is_an_operation_with_an_outside() {
        let all = operations::parse(&schema(), GOOD).expect("compiles");
        let names: Vec<_> = all.iter().map(|of| of.name.as_str()).collect();
        assert_eq!(names, ["Order.checkout", "Order.pay"]);
        let outside = all[0].outside.as_ref().expect("a function");
        assert_eq!(outside.hosts, ["api.pay.example", "localhost:9000"]);
        assert_eq!(outside.secrets, ["APP_PAY_KEY"]);
        assert!(all[1].outside.is_none());
        let hook = parse(&schema(), GOOD).expect("compiles").remove(0);
        assert_eq!(
            (hook.name.as_str(), hook.role.as_str()),
            ("payment", "payments")
        );
        assert_eq!(hook.outside.hosts, [""; 0]);
    }

    #[test]
    fn what_is_wrong_is_said() {
        for (from, to, code) in [
            ("api.pay.example", "https://api.pay.example", "P0204"),
            ("api.pay.example", "*.pay.example", "P0204"),
            ("api.pay.example", "api.pay.example/v1", "P0204"),
            ("api.pay.example", "API.pay.example", "P0204"),
            ("localhost:9000", "localhost:0", "P0204"),
            ("\"APP_PAY_KEY\"", "\"ATOM_KEY\"", "P0204"),
            ("[\"APP_PAY_KEY\"]", "\"APP_PAY_KEY\"", "P0204"),
            ("operations/pay.ts#checkout", "native:checkout", "P0190"),
            (
                "[functions.\"Order.checkout\"]",
                "[functions.\"Order.pay\"]",
                "P0190",
            ),
            (
                "[functions.\"Order.checkout\"]",
                "[functions.checkout]",
                "P0190",
            ),
            (
                "[functions.\"Order.checkout\"]",
                "[functions.\"Order.chekout\"]",
                "P0191",
            ),
            ("role = \"payments\"", "role = \"nobody\"", "P0203"),
            ("role = \"payments\"", "role = \"atom-admin\"", "P0204"),
            ("role = \"payments\"", "", "P0204"),
            ("[hooks.payment]", "[hooks.Payment]", "P0204"),
            ("operations/pay.ts#heard", "native:heard", "P0204"),
        ] {
            assert!(GOOD.contains(from), "{from}");
            let text = GOOD.replace(from, to);
            let mut found = operations::parse(&schema(), &text)
                .err()
                .unwrap_or_default();
            found.extend(parse(&schema(), &text).err().unwrap_or_default());
            let codes: Vec<_> = found.iter().map(|d| d.code.to_string()).collect();
            assert_eq!(codes, [code], "{from} -> {to}: {found:?}");
        }
    }

    #[test]
    fn a_secret_is_no_setting() {
        let all = operations::parse(&schema(), GOOD).expect("compiles");
        let of = |name: &str| {
            let text = format!("[settings]\n{name} = \"String\"");
            let settings = settings::parse(Runtime::Atom, &text).expect("compiles");
            told(&settings, all.iter().filter_map(|of| of.outside.as_ref())).is_some()
        };
        assert!(of("APP_PAY_KEY"));
        assert!(!of("APP_CURRENCY"));
    }
}

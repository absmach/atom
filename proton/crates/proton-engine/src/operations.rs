//! The code of an app's operations (`operations/*.ts`), as part of its project:
//! what is wrong with it, and the types it is written against.

use crate::clients;
use anyhow::{Context as _, Result};
use proton_core::diag::Diagnostic;
use proton_core::functions::Outside;
use proton_core::jobs::{self, Job};
use proton_core::operations::{self, Handler, Operation};
use proton_core::project::{self, Project};
use proton_core::schema::Schema;
use proton_core::settings::Setting;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The folder they are in.
pub const FOLDER: &str = "operations";
/// What makes an editor, and `tsc -p operations`, check the scripts.
pub(crate) const CONFIG: &str = r#"{
  "compilerOptions": {
    "strict": true,
    "noEmit": true,
    "target": "es2023",
    "lib": ["es2023"],
    "types": [],
    "module": "esnext",
    "moduleResolution": "bundler"
  }
}
"#;

/// The project in `dir`, with what is wrong with its scripts.
pub fn load(dir: &Path) -> std::io::Result<Project> {
    let mut p = project::load(dir)?;
    if let Err(wrong) = proton_script::prepare(dir, &p.operations, &p.hooks) {
        p.diagnostics.extend(wrong);
    }
    p.diagnostics.extend(clients::declared(dir).err());
    Ok(p)
}

/// What keeps Atom from starting the project: whatever is wrong with it, but
/// for its tests and properties, which Atom does not read.
pub fn stops(p: &Project) -> Option<&Diagnostic> {
    p.diagnostics.iter().find(|d| {
        !matches!(
            d.file.as_deref(),
            Some("access.tests.toml" | "access.props.cedar")
        )
    })
}

/// [`load`], for who works on the project: the types and the clients follow
/// its models.
pub fn open(dir: &Path) -> Result<Project> {
    let p = load(dir).with_context(|| format!("reading {}", dir.display()))?;
    if let Some(types) = types(&p) {
        keep(dir, &types).context("writing the types of the operations")?;
    }
    clients::keep(&p)?;
    Ok(p)
}

/// The types that the scripts of `p` are written against, if it has some.
pub fn types(p: &Project) -> Option<String> {
    let schema = p.schema.as_ref()?;
    let scripts = |of: &Operation| matches!(of.handler, Handler::Script { .. });
    (p.operations.iter().any(scripts) || !p.hooks.is_empty())
        .then(|| proton_script::types(schema, &p.operations, &p.hooks, &p.settings, &p.jobs))
}

fn keep(dir: &Path, types: &str) -> std::io::Result<()> {
    let at = dir.join(proton_script::TYPES_FILE);
    // Studio watches the folder: only what changed is written.
    if fs::read_to_string(&at).is_ok_and(|was| was == types) {
        return Ok(());
    }
    fs::create_dir_all(dir.join(FOLDER))?;
    let config = dir.join(FOLDER).join("tsconfig.json");
    if !config.exists() {
        fs::write(config, CONFIG)?;
    }
    fs::write(at, types)
}

/// The operations the project in `dir` declares, for its models; none while
/// something is wrong with them, which `atom check` says.
pub fn of(dir: &Path, schema: &Schema) -> Vec<Operation> {
    let settings = fs::read_to_string(dir.join("proton.toml")).unwrap_or_default();
    operations::parse(schema, &settings).unwrap_or_default()
}

/// Its jobs, likewise.
pub fn jobs_of(dir: &Path, schema: &Schema, operations: &[Operation]) -> Vec<Job> {
    let settings = fs::read_to_string(dir.join("proton.toml")).unwrap_or_default();
    jobs::parse(schema, operations, &settings).unwrap_or_default()
}

/// What runs for each operation of a project, and for each hook, which has its
/// name after [`HOOK`]. `None` where a script does not load. Without types and
/// comments: those change nothing.
pub struct Code(BTreeMap<String, Option<String>>);

/// As in proton.toml: `hooks.payment`.
const HOOK: &str = "hooks.";

impl Code {
    pub fn of(p: &Project) -> Self {
        let scripts = proton_script::prepare(&p.root, &p.operations, &p.hooks).ok();
        let text = |of: &Handler| match of {
            // The project does not have the code itself.
            Handler::Native(_) => Some(of.to_string()),
            Handler::Script { file, .. } => {
                let scripts = scripts.as_ref()?;
                Some(format!("{of}\n{}", proton_script::text(scripts, file)))
            }
        };
        let hooks = (p.hooks.iter()).map(|of| (format!("{HOOK}{}", of.name), text(&of.handler)));
        let operations = p.operations.iter();
        let operations = operations.map(|of| (of.name.clone(), text(&of.handler)));
        Self(operations.chain(hooks).collect())
    }

    /// The operations and hooks whose code is other than it `was`, or cannot be compared
    /// with it. A new one is new in the app's API.
    pub fn changed(&self, was: &Self) -> Vec<&str> {
        let now = self.0.iter();
        now.filter(|(name, code)| match was.0.get(*name) {
            Some(was) => code.is_none() || was != *code,
            None => false,
        })
        .map(|(name, _)| name.as_str())
        .collect()
    }

    /// Whether `operation` may go by the setting `name`: its script has the
    /// name in it, or the project does not have its code to look at.
    fn uses(&self, operation: &str, name: &str) -> bool {
        match self.0.get(operation) {
            Some(Some(text)) => text.starts_with("native:") || text.contains(name),
            _ => true,
        }
    }
}

/// How the settings of the app's code differ from what they were, each by its
/// name. What the environment sets is not the project's to say.
pub fn settings(was: &[Setting], now: &[Setting]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for of in now {
        let name = &of.name;
        let old = was.iter().find(|w| w.name == *name);
        let how = match (old, &of.default) {
            (Some(old), _) if old == of => continue,
            (None, None) => "is new, and has to be set".into(),
            (None, Some(is)) => format!("is new, and {is} where nothing sets it"),
            (Some(old), _) if old.ty != of.ty => format!("is a {}, and was a {}", of.ty, old.ty),
            (Some(_), None) => "has to be set, and had a default".into(),
            (Some(old), Some(is)) => match &old.default {
                Some(was) => format!("is {is} where nothing sets it, and was {was}"),
                None => format!("is {is} where nothing sets it, and had to be set"),
            },
        };
        out.push((name.clone(), format!("`{name}` {how}")));
    }
    let gone = was.iter().filter(|w| !now.iter().any(|n| n.name == w.name));
    out.extend(gone.map(|w| (w.name.clone(), format!("`{}` is gone", w.name))));
    out
}

/// How the jobs of the app differ from what they were.
pub fn jobs(was: &[Job], now: &[Job]) -> Vec<String> {
    let says = |of: &Job| {
        let says = format!("it {} as `{}`, {}", of.does(), of.role, of.when());
        (format!("the job `{}`", of.name), says)
    };
    differ(was.iter().map(says), now.iter().map(says))
}

/// How what the code of the app does outside of Atom differs from what it did:
/// where its functions and hooks send requests, and what other services call.
pub fn outside(was: &Project, now: &Project) -> Vec<String> {
    let says = |of: &Outside| {
        let all = |of: &[String]| format!("`{}`", of.join("`, `"));
        let hosts = match of.hosts.is_empty() {
            true => "sends nothing".into(),
            false => format!("sends to {}", all(&of.hosts)),
        };
        match of.secrets.is_empty() {
            true => hosts,
            false => format!("{hosts}, and has the secrets {}", all(&of.secrets)),
        }
    };
    let of = |p: &Project| {
        let functions = p.operations.iter();
        let functions = functions.filter_map(|of| Some((&of.name, says(of.outside.as_ref()?))));
        let functions = functions.map(|(name, says)| (format!("the function `{name}`"), says));
        let hooks = p.hooks.iter().map(|of| {
            let says = format!("runs as `{}`, {}", of.role, says(&of.outside));
            (format!("the hook `{}`", of.name), says)
        });
        functions.chain(hooks).collect::<Vec<_>>()
    };
    differ(of(was), of(now))
}

/// How what each of `now` says, by its name, differs from what it said.
fn differ(
    was: impl IntoIterator<Item = (String, String)>,
    now: impl IntoIterator<Item = (String, String)>,
) -> Vec<String> {
    let mut was: BTreeMap<_, _> = was.into_iter().collect();
    let mut out = Vec::new();
    for (name, says) in now {
        match was.remove(&name) {
            Some(old) if old == says => {}
            Some(old) => out.push(format!("{name} changed: {says}, and before {old}")),
            None => out.push(format!("{name} is new: {says}")),
        }
    }
    out.extend((was.into_iter()).map(|(name, old)| format!("{name} is gone: {old}")));
    out
}

/// The operations of `p` that a rule names and that may go by the setting
/// `name`, with their `code`.
pub fn trusted_with<'a>(p: &'a Project, code: &Code, name: &str) -> Vec<&'a str> {
    let names = p.operations.iter().map(|of| of.name.as_str());
    names
        .filter(|of| guards(p, of) && code.uses(of, name))
        .collect()
}

/// Whether a rule of `p` names `operation`: what may be written only inside it
/// is then for its code to guard. The code of a hook always does: it says whom
/// it believes.
pub fn guards(p: &Project, operation: &str) -> bool {
    if operation.starts_with(HOOK) {
        return true;
    }
    let name = format!("{operation:?}");
    (p.sources.iter()).any(|s| s.name.ends_with(".cedar") && s.text.contains(&name))
}

/// The scripts of the project in `dir`, by name: what Atom runs changes with
/// them.
pub fn scripts(dir: &Path) -> Vec<(String, String)> {
    fn walk(dir: &Path, name: &str, out: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(dir.join(name)).into_iter().flatten().flatten() {
            let name = format!("{name}/{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                walk(dir, &name, out);
            } else if (name.ends_with(".ts") || name.ends_with(".js")) && !name.ends_with(".d.ts") {
                let text = fs::read_to_string(entry.path()).unwrap_or_default();
                out.push((name, text));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, FOLDER, &mut out);
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proton_core::jobs::Starts;

    #[test]
    fn types_follow_the_models_and_a_wrong_script_is_told() {
        let dir = std::env::temp_dir().join(format!("proton-operations-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("schema")).unwrap();
        fs::create_dir_all(dir.join(FOLDER)).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        write(
            "proton.toml",
            "runtime = \"atom\"\n[operations.\"Note.close\"]\nresult = \"Note\"\n\
             handler = \"operations/close.ts#close\"\n",
        );
        write("schema/a.cedar", "");
        let model = |fields: &str| {
            write(
                "schema/a.cedarschema",
                &format!(
                    "@tenant entity Shop {{ admin: Role }};\n\
                     entity Note in [Shop] {{ shop: Shop, title: String{fields} }};\n\
                     action \"close\" appliesTo {{ principal: [Human], resource: [Note] }};"
                ),
            );
        };
        model("");
        let codes = || -> Vec<String> {
            let p = open(&dir).unwrap();
            p.diagnostics.iter().map(|d| d.code.to_string()).collect()
        };
        assert_eq!(codes(), ["P0194"]);
        write(
            "operations/close.ts",
            "import type { Operation } from \"./atom\"\n\
             export const close: Operation<\"Note.close\"> = async ({ target }) => target\n",
        );
        assert_eq!(codes(), Vec::<String>::new());
        let types = || fs::read_to_string(dir.join(proton_script::TYPES_FILE)).unwrap();
        assert!(!types().contains("pages"));
        model(", pages: Long");
        codes();
        assert!(types().contains("pages: bigint"), "{}", types());
        assert_eq!(scripts(&dir).len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_goes_outside_says_how_it_changed() {
        let dir = std::env::temp_dir().join(format!("proton-outside-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("schema")).unwrap();
        fs::create_dir_all(dir.join(FOLDER)).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        write(
            "schema/a.cedarschema",
            "@tenant entity Shop { admin: Role };\nentity Bill in [Shop] { shop: Shop };\n\
             action \"pay\" appliesTo { principal: [Human], resource: [Bill] };",
        );
        write(
            "schema/a.cedar",
            "permit (principal, action == Action::\"read\", resource is Bill)\n\
             when { context.platform_roles.contains(\"desk\") };",
        );
        write(
            "operations/pay.ts",
            "export const pay = async () => ({ url: \"\" })\nexport const heard = async () => null\n",
        );
        let with = |hosts: &str, hook: &str| {
            let function = "[functions.\"Bill.pay\"]\nresult = { url = \"String\" }\n\
                            handler = \"operations/pay.ts#pay\"";
            let text = format!("runtime = \"atom\"\n{function}\nhosts = {hosts}\n{hook}");
            write("proton.toml", &text);
            let p = load(&dir).unwrap();
            assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
            p
        };
        let was = with("[\"a.example\"]", "");
        let hook = "[hooks.payment]\nrole = \"desk\"\nsecrets = [\"APP_KEY\"]\n\
                    handler = \"operations/pay.ts#heard\"";
        let now = with("[\"a.example\", \"b.example\"]", hook);
        assert_eq!(
            outside(&was, &now),
            [
                "the function `Bill.pay` changed: sends to `a.example`, `b.example`, \
                 and before sends to `a.example`",
                "the hook `payment` is new: runs as `desk`, sends nothing, and has the secrets \
                 `APP_KEY`",
            ]
        );
        assert!(outside(&now, &now).is_empty());
        assert!(now.environment()["APP_KEY"]);

        // Whose code it is that says whom the app believes, a person looks at.
        let before = Code::of(&now);
        write(
            "operations/pay.ts",
            "export const pay = async () => ({ url: \"\" })\nexport const heard = async () => 1\n",
        );
        let code = Code::of(&now);
        let changed = code.changed(&before);
        assert_eq!(changed, ["Bill.pay", "hooks.payment"]);
        assert!(guards(&now, "hooks.payment") && !guards(&now, "Bill.pay"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_job_says_how_it_changed() {
        let of = |name: &str, starts: Starts| Job {
            name: name.into(),
            run: Some("Shop.tidy".into()),
            on: "Shop".into(),
            role: "jobs".into(),
            starts,
        };
        let daily = |at: i64| Starts::Every { every: 86400, at };
        let was = [of("a", daily(0)), of("b", Starts::Called {})];
        let now = [of("a", daily(5400)), of("c", Starts::Called {})];
        assert_eq!(
            jobs(&was, &now),
            [
                "the job `a` changed: it runs `Shop.tidy` as `jobs`, every 1d at 01:30 UTC, in each tenant, \
                 and before it runs `Shop.tidy` as `jobs`, every 1d at 00:00 UTC, in each tenant",
                "the job `c` is new: it runs `Shop.tidy` as `jobs`, when the code of an operation starts it",
                "the job `b` is gone: it runs `Shop.tidy` as `jobs`, when the code of an operation starts it",
            ]
        );
        assert!(jobs(&now, &now).is_empty());
    }
}

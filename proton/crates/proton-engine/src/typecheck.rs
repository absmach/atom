//! The types of an app's TypeScript operations, checked by the TypeScript that
//! is installed: against the models as they are now, whatever types the project
//! has written down. Atom does not need this to run them.

use crate::operations::{scripts, CONFIG, FOLDER};
use anyhow::{bail, Context as _, Result};
use proton_core::diag::Diagnostic;
use proton_core::operations::Handler;
use proton_core::project::Project;
use proton_harness::launch;
use serde_json::json;
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// The code of a type error.
pub const WRONG: &str = "P0198";
/// The code of types nobody checked.
const UNCHECKED: &str = "P0199";

pub type Checked = Vec<Diagnostic>;

const LONGEST: Duration = Duration::from_secs(20);

/// What is wrong with the types, or why they cannot be checked. Neither is among a project's own diagnostics, which Atom goes by.
pub fn problems(p: &Project) -> Checked {
    check(p).unwrap_or_else(|why| {
        let says = format!("the types of {FOLDER}/ are not checked: {why:#}");
        vec![Diagnostic::new(UNCHECKED, says)]
    })
}

/// What is wrong with the types. Nothing for a project without TypeScript, or
/// whose sources have to be mended first; an error when nobody knows.
pub fn check(p: &Project) -> Result<Checked> {
    let files: BTreeSet<&str> = (p.operations.iter())
        .filter_map(|of| match &of.handler {
            Handler::Script { file, .. } => Some(file.as_str()),
            Handler::Native(_) => None,
        })
        .filter(|f| f.ends_with(".ts"))
        .collect();
    let schema = p.schema.as_ref().filter(|_| p.diagnostics.is_empty());
    let (Some(schema), false) = (schema, files.is_empty()) else {
        return Ok(Vec::new());
    };
    // Not one the project brings: opening a project runs none of its programs.
    let tsc = launch::find_outside("tsc", &p.root)
        .context("TypeScript is not installed. Install it with `npm install -g typescript`")?;

    let copy = Copy::new()?;
    let write = |name: &str, text: &str| -> Result<()> {
        let at = copy.0.join(name);
        fs::create_dir_all(at.parent().context("no folder")?)?;
        fs::write(&at, text).with_context(|| format!("writing {}", at.display()))
    };
    for (name, text) in scripts(&p.root) {
        write(&name, &text)?;
    }
    let types = proton_script::types(schema, &p.operations, &p.settings);
    write(proton_script::TYPES_FILE, &types)?;
    let config = format!("{FOLDER}/tsconfig.json");
    let own = fs::read_to_string(p.root.join(&config));
    write(&config, own.as_deref().unwrap_or(CONFIG))?;
    // Its options, on every handler and what those import.
    let mut all: Vec<&str> = files.into_iter().collect();
    all.push(proton_script::TYPES_FILE);
    let here = json!({
        "extends": format!("./{config}"),
        "compilerOptions": { "noEmit": true, "incremental": false, "composite": false },
        "files": all,
        "include": [],
    });
    write("tsconfig.json", &here.to_string())?;
    let (ok, said) = run(&tsc, &copy.0, LONGEST)?;
    let found = read(&said)?;
    if !ok && found.is_empty() {
        bail!("{} says: {}", tsc.display(), said.trim());
    }
    Ok(found)
}

/// Run `tsc` in `dir`: whether it is content, and what it says.
fn run(tsc: &Path, dir: &Path, longest: Duration) -> Result<(bool, String)> {
    // A file takes all it says while nobody reads.
    let out = dir.join("said");
    let file = File::create(&out)?;
    let mut child = Command::new(tsc)
        .args(["-p", "tsconfig.json", "--pretty", "false"])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stderr(file.try_clone()?)
        .stdout(file)
        .spawn()
        .with_context(|| format!("starting {}", tsc.display()))?;
    let end = Instant::now() + longest;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            bail!("TypeScript took longer than {} s", longest.as_secs());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    Ok((status.success(), fs::read_to_string(out)?))
}

/// `operations/reserve.ts(18,17): error TS2551: Property …`, and the lines
/// after it that say more.
fn read(said: &str) -> Result<Checked> {
    let mut out: Checked = Vec::new();
    for line in said.lines() {
        if let (true, Some(last)) = (line.starts_with(' '), out.last_mut()) {
            last.message += "\n";
            last.message += line.trim_end();
            continue;
        }
        let Some((at, what)) = line.split_once("error TS") else {
            continue;
        };
        let place = (at.strip_suffix("): "))
            .and_then(|at| at.rsplit_once('('))
            .and_then(|(file, at)| Some((file, at.split_once(',')?)));
        let Some((file, (line, column))) = place else {
            bail!("TypeScript says: TS{what}");
        };
        let (code, says) = what.split_once(": ").unwrap_or((what, ""));
        out.push(
            Diagnostic::new(WRONG, format!("{says} (TS{code})"))
                .in_file(file)
                .at(format!("line {line}, column {column}")),
        );
    }
    Ok(out)
}

/// A folder to check in, gone afterwards.
struct Copy(PathBuf);

impl Copy {
    fn new() -> Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("proton-types-{}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        fs::create_dir(&dir).with_context(|| format!("making {}", dir.display()))?;
        Ok(Self(dir))
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_typescript_says_has_its_place() {
        let said = "operations/reserve.ts(18,17): error TS2551: Property 'prise' does not exist.\n\
                    \x20 Did you mean 'price'?\n";
        let found = read(said).unwrap();
        assert_eq!(found.len(), 1);
        let d = &found[0];
        assert_eq!(
            (d.code, d.file.as_deref(), d.path.as_deref()),
            (
                "P0198",
                Some("operations/reserve.ts"),
                Some("line 18, column 17")
            )
        );
        assert_eq!(
            d.message,
            "Property 'prise' does not exist. (TS2551)\n  Did you mean 'price'?"
        );
        // Of its settings, it says no place: nothing was checked.
        assert!(read("error TS18003: No inputs were found.\n").is_err());
        assert!(read("").unwrap().is_empty());
    }

    #[test]
    fn one_that_never_ends_is_stopped() {
        let dir = Copy::new().unwrap();
        let slow = dir.0.join("slow");
        fs::write(&slow, "#!/bin/sh\nexec sleep 30\n").unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        fs::set_permissions(&slow, mode).unwrap();
        let why = run(&slow, &dir.0, Duration::ZERO).unwrap_err();
        assert!(why.to_string().contains("took longer"), "{why}");
    }

    #[test]
    fn a_wrong_field_is_found_whatever_the_project_has_written_down() {
        let shop = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples/shop");
        let mut p = crate::operations::load(&shop).unwrap();
        assert_eq!(problems(&p), []);
        // Its declarations still have a price: the model is what counts.
        let item = p.schema.as_mut().unwrap().models.get_mut("Item").unwrap();
        item.fields.shift_remove("price").unwrap();
        let found = problems(&p);
        assert!(found.iter().any(|d| d.code == "P0198"), "{found:?}");
        assert!(found[0].message.contains("price"), "{found:?}");
        p.operations.clear();
        assert_eq!(problems(&p), []);
    }
}

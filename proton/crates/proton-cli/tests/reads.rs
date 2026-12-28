//! What a project's files are after a command that only looks at them.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A copy of an example.
struct Copy(PathBuf);

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let into = to.join(entry.file_name());
        match entry.path().is_dir() {
            true if entry.file_name() == ".proton" => {}
            true => copy(&entry.path(), &into),
            false => drop(fs::copy(entry.path(), into).unwrap()),
        }
    }
}

/// `name` for the test `of`: tests run side by side.
fn example(name: &str, of: &str) -> Copy {
    let dir = std::env::temp_dir().join(format!("proton-reads-{of}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples");
    copy(&examples.join(name), &dir);
    Copy(dir)
}

fn proton(args: &[&str], dir: &Copy) -> Output {
    let mut proton = Command::new(env!("CARGO_BIN_EXE_proton"));
    proton.args(args).arg(&dir.0).output().unwrap()
}

fn done(out: Output) {
    assert!(out.status.success(), "{out:?}");
}

/// An old client stays old, and is reported, until `check` writes it.
#[test]
fn tests_leave_an_old_client_as_it_is() {
    let shop = example("shop", "client");
    let client = shop.0.join("clients/typescript/atom.ts");
    done(proton(&["check"], &shop));
    let current = fs::read_to_string(&client).unwrap();
    let old = format!("{current}// old\n");
    fs::write(&client, &old).unwrap();
    for command in ["test", "matrix", "release"] {
        let out = proton(&[command], &shop);
        assert_eq!(fs::read_to_string(&client).unwrap(), old, "{command}");
        let said = [out.stdout, out.stderr].concat();
        let said = String::from_utf8_lossy(&said);
        assert!(said.contains("atom.ts is not as the models are"), "{said}");
    }
    done(proton(&["check"], &shop));
    assert_eq!(fs::read_to_string(&client).unwrap(), current);
}

#[test]
fn migrate_takes_the_database_from_the_project() {
    let shop = example("shop", "migrate");
    fs::remove_dir_all(shop.0.join("migrations")).unwrap();
    done(proton(&["migrate", "--draft"], &shop));
    assert!(shop.0.join("migrations/sqlite/0001_init.sql").exists());
    assert!(!shop.0.join("migrations/postgres").exists());
    done(proton(&["migrate", "--finish"], &shop));
}

#[test]
fn tests_run_on_each_database_named() {
    let app = example("first-app", "databases");
    let out = proton(&["test", "--sql", "--pg", "--json"], &app);
    let said = String::from_utf8_lossy(&out.stdout);
    for database in ["SQLite", "Postgres"] {
        assert!(said.contains(database), "{database}: {out:?}");
    }
    assert!(out.status.success(), "{said}");
}

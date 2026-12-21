//! The database a run uses: `.proton/atom.sqlite`, the app's migrations and
//! seeds recorded the way Atom records them, apart from Studio's development
//! database, which keeps its own record. Everyone in it signs in with the
//! same development password. Change it only while Atom is stopped.

use crate::db::{self, Conn};
use crate::reset::{self, Filled, Scripts};
use anyhow::{bail, ensure, Context as _, Result};
use proton_core::sql::Dialect;
use sha2::{Digest as _, Sha256};
use std::path::{Path, PathBuf};

pub const FILE: &str = ".proton/atom.sqlite";
/// The seeds the database was built with, by checksum.
const SEEDED: &str = ".proton/atom.seeds";
/// What everyone signs in with, the administrator included. Atom listens on
/// this machine only.
pub const PASSWORD: &str = "atom-development";

/// Someone to sign in as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    /// What the sign-in form takes.
    pub identifier: String,
    pub name: String,
    /// Each tenant they belong to, with their roles in it.
    pub tenants: Vec<Membership>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Membership {
    pub id: String,
    pub name: String,
    pub roles: Vec<String>,
}

/// `Acme: admin, support`
impl std::fmt::Display for Membership {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.name)?;
        if !self.roles.is_empty() {
            write!(f, ": {}", self.roles.join(", "))?;
        }
        Ok(())
    }
}

impl Person {
    /// Their tenants and roles in one line.
    pub fn summary(&self, between: &str) -> String {
        let all: Vec<String> = self.tenants.iter().map(ToString::to_string).collect();
        all.join(between)
    }
}

pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// The SQLite migrations, by name.
pub fn migrations(dir: &Path) -> Vec<(String, String)> {
    db::sql_files(&dir.join("migrations/sqlite"))
}

/// Build the database anew from the migrations and seeds.
pub fn build(dir: &Path) -> Result<Filled> {
    let scripts = Scripts::read(dir, Dialect::Sqlite)?;
    let path = reset::project_file(dir, Path::new(FILE))?;
    let filled = reset::replace_sqlite(&path, &scripts, |c| record(c, &migrations(dir)))?;
    std::fs::write(dir.join(SEEDED), seeds(dir))?;
    Ok(filled)
}

fn seeds(dir: &Path) -> String {
    // Seeds that are wrong count as others: building says what is wrong.
    checksums(&crate::seeds::sql(dir, Dialect::Sqlite).unwrap_or_default())
        .iter()
        .map(|(name, sum)| format!("{sum} {name}\n"))
        .collect()
}

/// Whether the project's seeds are others than the database was built with:
/// only building it anew loads them.
pub fn seeds_changed(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(SEEDED)).unwrap_or_default() != seeds(dir)
}

/// Record the migrations as Atom does, in place of Studio's record.
fn record(c: &mut Conn, files: &[(String, String)]) -> Result<()> {
    c.batch(
        "DROP TABLE proton_migrations;
         CREATE TABLE app_migrations (
           name TEXT PRIMARY KEY,
           checksum BLOB NOT NULL,
           applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')
         );",
    )?;
    for (name, text) in files {
        c.batch(&format!(
            "INSERT INTO app_migrations (name, checksum) VALUES ('{}', x'{}');",
            name.replace('\'', "''"),
            checksum(text)
        ))?;
    }
    Ok(())
}

fn checksum(text: &str) -> String {
    format!("{:X}", Sha256::digest(text.as_bytes()))
}

/// The migrations the database has, with their checksums.
pub fn applied(dir: &Path) -> Result<Vec<(String, String)>> {
    let mut c = db::open_sqlite(&path(dir))?;
    Ok(
        c.query("SELECT name, hex(checksum) FROM app_migrations ORDER BY name")?
            .1
            .into_iter()
            .filter_map(|r| {
                r.try_into()
                    .ok()
                    .map(|[name, sum]: [String; 2]| (name, sum))
            })
            .collect(),
    )
}

pub fn checksums(files: &[(String, String)]) -> Vec<(String, String)> {
    files
        .iter()
        .map(|(n, t)| (n.clone(), checksum(t)))
        .collect()
}

/// Atom only runs new migrations after the ones it has, unchanged.
pub fn check_history(applied: &[(String, String)], files: &[(String, String)]) -> Result<()> {
    let now = checksums(files);
    for (i, old) in applied.iter().enumerate() {
        ensure!(
            now.get(i) == Some(old),
            "migration {} changed after it ran: reset the run database",
            old.0
        );
    }
    Ok(())
}

/// Give everyone without a password the development one, which Atom made for
/// the administrator. False before Atom's first start, which makes its tables.
pub fn give_passwords(dir: &Path) -> Result<bool> {
    let mut c = db::open_sqlite(&path(dir))?;
    if !has_table(&mut c, "credentials")? {
        return Ok(false);
    }
    // Atom's triggers for certificates name this function of its own. They
    // never run for a password, but SQLite wants every name to exist.
    if let Conn::Sqlite(c, _) = &c {
        c.create_scalar_function(
            "atom_timestamp",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8,
            |_| -> rusqlite::Result<String> {
                Err(rusqlite::Error::UserFunctionError(
                    "only Atom has atom_timestamp".into(),
                ))
            },
        )?;
    }
    c.batch(
        "INSERT INTO credentials (entity_id, kind, secret_hash)
         SELECT e.id, 'password', a.secret_hash
         FROM entities e, credentials a
         WHERE a.kind = 'password' AND a.entity_id = x'00000000000000000000000000000001'
           AND e.kind = 'human' AND e.deleted_at IS NULL
           AND NOT EXISTS (SELECT 1 FROM credentials c
                           WHERE c.entity_id = e.id AND c.kind = 'password');",
    )
    .context("giving the seeded people a password")?;
    Ok(true)
}

fn has_table(c: &mut Conn, name: &str) -> Result<bool> {
    let found = c.query(&format!(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name = '{name}'"
    ))?;
    Ok(!found.1.is_empty())
}

/// The people who can sign in, the administrator first.
pub fn people(dir: &Path) -> Result<Vec<Person>> {
    let mut c = db::open_sqlite(&path(dir))?;
    let rows = c.query(
        "SELECT lower(hex(e.id)), e.name, coalesce(t.name, ''),
                coalesce((SELECT group_concat(value, ', ') FROM json_each(m.roles)), ''),
                (SELECT count(*) FROM entities o WHERE o.name = e.name AND o.deleted_at IS NULL),
                coalesce(lower(hex(t.id)), '')
         FROM entities e
         LEFT JOIN tenant_memberships m ON m.principal_id = e.id AND m.status = 'active'
         LEFT JOIN tenants t ON t.id = m.tenant_id
         WHERE e.kind = 'human' AND e.status = 'active' AND e.deleted_at IS NULL
         ORDER BY e.id <> x'00000000000000000000000000000001', e.name, e.id, t.name",
    )?;
    let mut people: Vec<(String, Person)> = Vec::new();
    for row in rows.1 {
        let Ok([id, name, tenant, roles, called, tenant_id]) = <[String; 6]>::try_from(row) else {
            bail!("reading the people to sign in as")
        };
        if people.last().is_none_or(|p| p.0 != id) {
            // A name two callers share signs neither in: the id does.
            let identifier = if called == "1" {
                name.clone()
            } else {
                uuid(&id)
            };
            let tenants = Vec::new();
            people.push((
                id,
                Person {
                    identifier,
                    name,
                    tenants,
                },
            ));
        }
        if let Some((_, p)) = people.last_mut().filter(|_| !tenant.is_empty()) {
            p.tenants.push(Membership {
                id: uuid(&tenant_id),
                name: tenant,
                roles: roles
                    .split(", ")
                    .filter(|r| !r.is_empty())
                    .map(String::from)
                    .collect(),
            });
        }
    }
    Ok(people.into_iter().map(|p| p.1).collect())
}

fn uuid(hex: &str) -> String {
    let part = |r| hex.get(r).unwrap_or_default();
    [
        part(0..8),
        part(8..12),
        part(12..16),
        part(16..20),
        part(20..32),
    ]
    .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_that_were_not_loaded_are_noticed() {
        let dir = std::env::temp_dir().join(format!("proton_seeds_{}", std::process::id()));
        for d in ["seeds/sqlite", "migrations/sqlite"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(dir.join("migrations/sqlite/1.sql"), "CREATE TABLE a (x);").unwrap();
        assert!(!seeds_changed(&dir), "there are none");
        build(&dir).unwrap();
        std::fs::write(dir.join("seeds/sqlite/1.sql"), "INSERT INTO a VALUES (1);").unwrap();
        let added = seeds_changed(&dir);
        build(&dir).unwrap();
        let built = seeds_changed(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!([added, built], [true, false]);
    }

    #[test]
    fn only_new_files_may_follow_what_ran() {
        let file = |n: &str, t: &str| (n.to_string(), t.to_string());
        let ran = checksums(&[file("1.sql", "a")]);
        check_history(&ran, &[file("1.sql", "a"), file("2.sql", "b")]).unwrap();
        for files in [
            vec![],
            vec![file("1.sql", "changed")],
            vec![file("0.sql", "b"), file("1.sql", "a")],
        ] {
            let e = check_history(&ran, &files).unwrap_err();
            assert!(e.to_string().contains("1.sql changed"), "{e}");
        }
    }

    #[test]
    fn people_are_named_so_that_one_signs_in() {
        let dir = std::env::temp_dir().join(format!("proton_people_{}", std::process::id()));
        let mut c = db::open_sqlite(&path(&dir)).unwrap();
        c.batch(
            "CREATE TABLE entities (id BLOB, kind TEXT, name TEXT, status TEXT, deleted_at TEXT);
             CREATE TABLE tenants (id BLOB, name TEXT);
             CREATE TABLE tenant_memberships (tenant_id BLOB, principal_id BLOB, roles TEXT, status TEXT);
             INSERT INTO tenants VALUES (x'01', 'Acme'), (x'02', 'Bolt');
             INSERT INTO entities VALUES
               (x'00000000000000000000000000000001', 'human', 'admin', 'active', NULL),
               (x'00000000000000000000000000000011', 'human', 'Ana', 'active', NULL),
               (x'00000000000000000000000000000012', 'human', 'Bo', 'active', NULL),
               (x'00000000000000000000000000000013', 'human', 'Bo', 'active', NULL),
               (x'00000000000000000000000000000014', 'human', 'Off', 'suspended', NULL),
               (x'00000000000000000000000000000015', 'device', 'Meter', 'active', NULL);
             INSERT INTO tenant_memberships VALUES
               (x'01', x'00000000000000000000000000000011', '[\"admin\",\"support\"]', 'active'),
               (x'02', x'00000000000000000000000000000011', '[]', 'active'),
               (x'01', x'00000000000000000000000000000012', '[]', 'left');",
        )
        .unwrap();
        drop(c);
        let people = people(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        let people = people.unwrap();
        assert_eq!(
            people
                .iter()
                .map(|p| p.identifier.as_str())
                .collect::<Vec<_>>(),
            [
                "admin",
                "Ana",
                "00000000-0000-0000-0000-000000000012",
                "00000000-0000-0000-0000-000000000013"
            ]
        );
        assert_eq!(people[1].summary("; "), "Acme: admin, support; Bolt");
        assert!(people[2].tenants.is_empty());
    }
}

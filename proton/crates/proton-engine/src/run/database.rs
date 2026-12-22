//! The people in the project's database, to sign in as. Everyone has the
//! same development password.

use crate::db::{self, Conn};
use anyhow::{bail, ensure, Context as _, Result};
use proton_core::sql::Dialect;
use std::path::Path;

/// What everyone signs in with, the administrator included. Atom listens on
/// this machine only.
pub const PASSWORD: &str = "atom-development";

/// Someone to sign in as.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Person {
    /// What the sign-in form takes.
    pub identifier: String,
    pub name: String,
    /// Each tenant they belong to, with their roles in it.
    pub tenants: Vec<Membership>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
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

/// The migrations for `d`, by name.
pub fn migrations(dir: &Path, d: Dialect) -> Vec<(String, String)> {
    db::sql_files(&dir.join("migrations").join(db::dialect_dir(d)))
}

/// Whether the project's seeds are others than the database was filled with:
/// only building it anew loads changed ones.
pub fn seeds_changed(c: &mut Conn, dir: &Path) -> Result<bool> {
    // Seeds that are wrong count as others: building says what is wrong.
    let now = crate::seeds::sql(dir, c.dialect()).map(|s| db::checksums(&s));
    let loaded = c.seeded()?;
    Ok(now.map_or(true, |now| now != loaded))
}

/// Atom only runs new migrations after the ones it has, unchanged.
pub fn check_history(applied: &[(String, String)], files: &[(String, String)]) -> Result<()> {
    let now = db::checksums(files);
    for (i, old) in applied.iter().enumerate() {
        ensure!(
            now.get(i) == Some(old),
            "migration {} changed or went after it ran: reset the database",
            old.0
        );
    }
    Ok(())
}

/// Give everyone without a password the development one, which Atom made for
/// the administrator. False before Atom's first start, which makes its tables.
pub fn give_passwords(c: &mut Conn) -> Result<bool> {
    let (tables, admin) = match c.dialect() {
        Dialect::Postgres => (
            "SELECT tablename FROM pg_tables WHERE schemaname = current_schema() AND tablename",
            "'00000000-0000-0000-0000-000000000001'",
        ),
        Dialect::Sqlite => (
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name",
            "x'00000000000000000000000000000001'",
        ),
    };
    if c.query(&format!("{tables} = 'credentials'"))?.1.is_empty() {
        return Ok(false);
    }
    // Atom's triggers for certificates name this function of its own. They
    // never run for a password, but SQLite wants every name to exist.
    if let Conn::Sqlite(c, _) = &*c {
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
    c.batch(&format!(
        "INSERT INTO credentials (entity_id, kind, secret_hash)
         SELECT e.id, 'password', a.secret_hash
         FROM entities e, credentials a
         WHERE a.kind = 'password' AND a.entity_id = {admin}
           AND e.kind = 'human' AND e.deleted_at IS NULL
           AND NOT EXISTS (SELECT 1 FROM credentials c
                           WHERE c.entity_id = e.id AND c.kind = 'password');"
    ))
    .context("giving the seeded people a password")?;
    Ok(true)
}

/// The most people to offer to sign in as.
pub const PEOPLE: usize = 30;

/// The people who can sign in, up to [`PEOPLE`]: the administrator, then one
/// for each set of roles in each tenant, then the others. Those a seed names
/// come before those it generates.
pub fn people(c: &mut Conn) -> Result<Vec<Person>> {
    let (id, tenant, roles) = match c.dialect() {
        Dialect::Postgres => ("e.id::text", "t.id::text", "array_to_string(m.roles, ', ')"),
        Dialect::Sqlite => (
            "lower(hex(e.id))",
            "lower(hex(t.id))",
            "(SELECT group_concat(value, ', ') FROM json_each(m.roles))",
        ),
    };
    let generated = "'00000000000040008000";
    let generated = format!(
        "{generated}{:012x}' AND {generated}ffffffffffff'",
        crate::generate::IDS + 1
    );
    let hex = format!("replace({id}, '-', '')");
    let rows = c.query(&format!(
        "SELECT {id}, e.name, coalesce(t.name, ''), coalesce({roles}, ''),
                (SELECT count(*) FROM entities o WHERE o.name = e.name AND o.deleted_at IS NULL),
                coalesce({tenant}, '')
         FROM (SELECT id, name, min(CASE WHEN place = 0 THEN 0 WHEN nth = 1 THEN 1 ELSE 2 END) AS turn, place
               FROM (SELECT p.id, p.name, p.place,
                            row_number() OVER (PARTITION BY m.tenant_id, m.roles
                                               ORDER BY p.place, p.name, p.id) AS nth
                     FROM (SELECT e.id, e.name,
                                  CASE WHEN {hex} = '00000000000000000000000000000001' THEN 0
                                       WHEN {hex} BETWEEN {generated} THEN 2 ELSE 1 END AS place
                           FROM entities e
                           WHERE e.kind = 'human' AND e.status = 'active' AND e.deleted_at IS NULL) p
                     LEFT JOIN tenant_memberships m ON m.principal_id = p.id AND m.status = 'active') r
               GROUP BY id, name, place
               ORDER BY turn, place, name, id LIMIT {PEOPLE}) e
         LEFT JOIN tenant_memberships m ON m.principal_id = e.id AND m.status = 'active'
         LEFT JOIN tenants t ON t.id = m.tenant_id
         ORDER BY e.turn, e.place, e.name, e.id, t.name"
    ))?;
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

/// An id as Atom writes it, from the hex SQLite gives.
fn uuid(hex: &str) -> String {
    if hex.contains('-') {
        return hex.into();
    }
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
        std::fs::create_dir_all(dir.join("seeds/sqlite")).unwrap();
        let mut c = db::memory().unwrap();
        c.batch("CREATE TABLE a (x);").unwrap();
        let none = seeds_changed(&mut c, &dir).unwrap();
        let sql = "INSERT INTO a VALUES (1);";
        std::fs::write(dir.join("seeds/sqlite/1.sql"), sql).unwrap();
        let added = seeds_changed(&mut c, &dir).unwrap();
        c.seed("1.sql", sql).unwrap();
        let loaded = seeds_changed(&mut c, &dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!([none, added, loaded], [false, true, false]);
    }

    #[test]
    fn only_new_files_may_follow_what_ran() {
        let file = |n: &str, t: &str| (n.to_string(), t.to_string());
        let ran = db::checksums(&[file("1.sql", "a")]);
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
        let mut c = db::memory().unwrap();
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
        let people = people(&mut c).unwrap();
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

    #[test]
    fn someone_with_each_set_of_roles_is_offered_before_the_others() {
        let mut c = db::memory().unwrap();
        c.batch(
            "CREATE TABLE entities (id BLOB, kind TEXT, name TEXT, status TEXT, deleted_at TEXT);
             CREATE TABLE tenants (id BLOB, name TEXT);
             CREATE TABLE tenant_memberships (tenant_id BLOB, principal_id BLOB, roles TEXT, status TEXT);
             INSERT INTO tenants VALUES (x'01', 'Acme');",
        )
        .unwrap();
        // More named clerks than fit, and the one admin is generated.
        let mut add = |id: String, name: &str, role: &str| {
            c.batch(&format!(
                "INSERT INTO entities VALUES (x'{id}', 'human', '{name}', 'active', NULL);
                 INSERT INTO tenant_memberships VALUES (x'01', x'{id}', '[\"{role}\"]', 'active');"
            ))
            .unwrap();
        };
        for n in 0..PEOPLE + 5 {
            add(
                format!("{:032x}", n + 16),
                &format!("clerk {n:02}"),
                "clerk",
            );
        }
        add("00000000000040008000000000100000".into(), "zoe", "admin");
        add(
            format!("00000000000040008000{:012x}", crate::generate::IDS + 9),
            "yan",
            "owner",
        );
        let people = people(&mut c).unwrap();
        assert_eq!(people.len(), PEOPLE);
        let first: Vec<&str> = people[..4].iter().map(|p| p.name.as_str()).collect();
        assert_eq!(first, ["clerk 00", "yan", "zoe", "clerk 01"]);
    }
}

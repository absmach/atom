//! Sample data. `seeds/NNNN_name.toml` holds `[fixtures]` and `[[grant]]` as
//! a tests file does, for any database; each file is checked against the
//! schema, and every reference must point at a record of this file or an
//! earlier one. `[[generate]]` blocks make many records (see `generate`).
//! They become SQL only when a database is filled. SQL written
//! by hand, in `seeds/<dialect>/`, loads into that database alone.

use crate::db;
use crate::generate::Generator;
use crate::sandbox::{inserts, Insert, V};
use anyhow::{Context, Result};
use proton_core::cases::{self, Suite};
use proton_core::eval::Val;
use proton_core::schema::{FieldType, Runtime, Schema, GRANT};
use proton_core::sql::{ident, Dialect};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The project's seed files in the fixture format, in the order they load.
pub fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir.join("seeds"))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    out.sort();
    out
}

/// What the seed files of the project in `dir` are for dialect `d`, by
/// name, size and time: what [`sql`] reads, to tell when it would read
/// something else.
pub fn stamp(dir: &Path, d: Dialect) -> Vec<(PathBuf, u64, Option<std::time::SystemTime>)> {
    let seeds = dir.join("seeds");
    let mut out: Vec<_> = [seeds.clone(), seeds.join(db::dialect_dir(d))]
        .iter()
        .flat_map(|f| std::fs::read_dir(f).into_iter().flatten())
        .filter_map(|e| {
            let e = e.ok()?;
            let m = e.metadata().ok()?;
            m.is_file().then(|| (e.path(), m.len(), m.modified().ok()))
        })
        .collect();
    out.sort();
    out
}

/// A seed file as the person keeps it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Seed {
    /// Relative to the project: `seeds/0001_demo.toml`.
    pub file: String,
    /// The one database SQL written by hand is for; fixtures are for any.
    pub only: Option<Dialect>,
}

/// The seed files: the fixtures, then the SQL written by hand.
pub fn list(dir: &Path) -> Vec<Seed> {
    let name = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let mut out: Vec<Seed> = files(dir)
        .iter()
        .map(|p| Seed {
            file: format!("seeds/{}", name(p)),
            only: None,
        })
        .collect();
    for d in [Dialect::Postgres, Dialect::Sqlite] {
        let folder = format!("seeds/{}", db::dialect_dir(d));
        for (file, _) in db::sql_files(&dir.join(&folder)) {
            out.push(Seed {
                file: format!("{folder}/{file}"),
                only: Some(d),
            });
        }
    }
    out
}

/// Each seed file read and checked, or what is wrong with them.
pub fn read(dir: &Path, schema: &Schema) -> Result<Vec<(PathBuf, Suite)>, Vec<String>> {
    let mut out = Vec::new();
    let mut errors = Vec::new();
    // The records the files so far hold, by model.
    let mut known: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
    let mut generator = Generator::new(schema);
    for path in files(dir) {
        let name = format!(
            "seeds/{}",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                errors.push(format!("{name}: {e}"));
                continue;
            }
        };
        let mut suite = match cases::parse(schema, &name, &text) {
            Ok(s) => s,
            Err(ds) => {
                errors.extend(
                    ds.iter()
                        .map(|d| format!("{name}: {} {}", d.code, d.message)),
                );
                continue;
            }
        };
        if let Err(es) = generator.file(&name, &text, &mut suite) {
            errors.extend(es.into_iter().map(|e| format!("{name}: {e}")));
        }
        for (model, recs) in &suite.world.records {
            known.entry(model.clone()).or_default().extend(recs.keys());
        }
        errors.extend(
            dangling(schema, &suite, &known)
                .into_iter()
                .map(|e| format!("{name}: {e}")),
        );
        out.push((path, suite));
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

/// The references of `suite` to no record `known` has, and the required
/// fields its records leave out: a test fills those in, a seed may not.
fn dangling(
    schema: &Schema,
    suite: &Suite,
    known: &BTreeMap<String, BTreeSet<i64>>,
) -> Vec<String> {
    let has = |model: &str, id: i64| known.get(model).is_some_and(|ids| ids.contains(&id));
    let mut out = Vec::new();
    for (model, recs) in &suite.world.records {
        let m = &schema.models[model];
        for (id, rec) in recs {
            for f in m.fields.values() {
                let to: Vec<(String, i64)> = match (&f.ty, rec.get(&f.name)) {
                    (FieldType::Ref { target }, Some(Val::Int(to))) => vec![(target.clone(), *to)],
                    (FieldType::PrincipalRef, Some(Val::Ent(e))) => vec![(e.model.clone(), e.id)],
                    (FieldType::Many { .. }, Some(Val::List(es))) => {
                        es.iter().map(|e| (e.model.clone(), e.id)).collect()
                    }
                    (_, None)
                        if !f.optional
                            && f.default.is_none()
                            && !f.implicit
                            && f.stamp.is_none() =>
                    {
                        if !matches!(f.ty, FieldType::Many { .. }) {
                            out.push(format!("{model}#{id} leaves out `{}`", f.name));
                        }
                        Vec::new()
                    }
                    _ => Vec::new(),
                };
                for (target, to) in to {
                    if !has(&target, to) {
                        out.push(format!(
                            "{model}#{id}.{} is {target}#{to}, which no seed holds",
                            f.name
                        ));
                    }
                }
            }
        }
    }
    for g in &suite.world.grants {
        for e in [&g.principal, &g.resource] {
            if !has(&e.model, e.id) {
                out.push(format!(
                    "a grant names {}#{}, which no seed holds",
                    e.model, e.id
                ));
            }
        }
    }
    out
}

/// The most rows one statement inserts.
const ROWS: usize = 1000;

/// The SQL that loads `suite` on `d`.
pub(crate) fn render(schema: &Schema, suite: &Suite, d: Dialect) -> Result<String> {
    let atom = schema.runtime == Runtime::Atom;
    let mut out = String::new();
    // Rows of one table, in the order they come, go in one statement.
    let mut groups: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
    let mut kinds: HashMap<String, HashMap<String, Column>> = HashMap::new();
    for r in inserts(schema, suite)? {
        let Insert { table, cols, vals } = r;
        let kinds = kinds
            .entry(table.clone())
            .or_insert_with(|| columns(schema, &table));
        // A grant's id and a link's are the database's to give.
        let generated_id = table == schema.models.get(GRANT).map_or("", |g| g.table.as_str())
            || schema.models.values().any(|m| m.join && m.table == table);
        let mut names = Vec::new();
        let mut row = Vec::new();
        for (c, v) in cols.iter().zip(&vals) {
            if c == "id" && generated_id {
                continue;
            }
            let bare = c.trim_matches('"');
            let kind = kinds.get(bare).copied().unwrap_or_default();
            // A time the database gives: a test fixture has 0 in its place.
            if kind == Column::Stamp && matches!(v, V::Int(0)) {
                continue;
            }
            let id = kind == Column::Id && matches!(v, V::Int(_));
            let array = atom && d == Dialect::Postgres && kind == Column::Roles;
            names.push(c.clone());
            row.push(literal(v, id && atom, array, d));
        }
        match groups.last_mut() {
            Some((t, n, rows)) if *t == table && *n == names && rows.len() < ROWS => {
                rows.push(format!("({})", row.join(", ")))
            }
            _ => groups.push((table, names, vec![format!("({})", row.join(", "))])),
        }
    }
    for (table, names, rows) in groups {
        out.push_str(&format!(
            "\nINSERT INTO {} ({}) VALUES\n  {};\n",
            ident(&table),
            names.join(", "),
            rows.join(",\n  ")
        ));
    }
    Ok(out)
}

/// What a column holds, where it matters to how a value is written.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Column {
    #[default]
    Plain,
    /// A record's id: its key, a reference, or one of a grant's.
    Id,
    Roles,
    /// A time set as the record is written.
    Stamp,
}

fn columns(schema: &Schema, table: &str) -> HashMap<String, Column> {
    let mut out = HashMap::from([("id".to_string(), Column::Id)]);
    if schema.models.get(GRANT).is_some_and(|g| g.table == table) {
        let ids = [
            "tenant_id",
            "role_id",
            "principal_id",
            "group_id",
            "resource_id",
        ];
        out.extend(ids.map(|c| (c.to_string(), Column::Id)));
        return out;
    }
    let models = schema.models.values().filter(|m| m.table == table);
    for f in models.flat_map(|m| m.fields.values()) {
        let kind = match &f.ty {
            FieldType::Ref { .. } | FieldType::PrincipalRef => Column::Id,
            FieldType::Roles => Column::Roles,
            _ if f.stamp.is_some() => Column::Stamp,
            _ => continue,
        };
        out.insert(f.column.clone(), kind);
    }
    out
}

/// `v` as SQL: an id as the UUID it stands for where ids are UUIDs, roles
/// as a text array on Atom's PostgreSQL.
fn literal(v: &V, uuid: bool, array: bool, d: Dialect) -> String {
    let text = |s: &str| format!("'{}'", s.replace('\'', "''"));
    match v {
        V::Null => "NULL".into(),
        V::Int(n) if uuid => {
            let hex = format!(
                "00000000000040008000{:012x}",
                (*n as u64) & 0xffff_ffff_ffff
            );
            match d {
                Dialect::Sqlite => format!("x'{hex}'"),
                Dialect::Postgres => format!(
                    "'{}-{}-{}-{}-{}'",
                    &hex[..8],
                    &hex[8..12],
                    &hex[12..16],
                    &hex[16..20],
                    &hex[20..]
                ),
            }
        }
        V::Int(n) => n.to_string(),
        V::Bool(b) => d.bool_lit(*b).into(),
        V::Text(s) if array => {
            let items: Vec<String> = serde_json::from_str(s).unwrap_or_default();
            let items: Vec<String> = items.iter().map(|i| text(i)).collect();
            format!("ARRAY[{}]::text[]", items.join(", "))
        }
        V::Text(s) => text(s),
    }
}

/// The fixtures of the seeds, looked through.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Checked {
    /// What is wrong with them.
    pub problems: Vec<String>,
    /// How many records they hold and generate, by model.
    pub records: BTreeMap<String, usize>,
}

/// Check the seeds written as fixtures. Studio asks at each change of the
/// project, so the last answer is kept.
pub fn check(dir: &Path, schema: &Schema) -> Checked {
    static LAST: Mutex<Option<(u64, Checked)>> = Mutex::new(None);
    let mut of = DefaultHasher::new();
    for path in files(dir) {
        std::fs::read(&path).unwrap_or_default().hash(&mut of);
        path.hash(&mut of);
    }
    serde_json::to_string(schema)
        .unwrap_or_default()
        .hash(&mut of);
    let of = of.finish();
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, checked)) = last.as_ref().filter(|l| l.0 == of) {
        return checked.clone();
    }
    let mut out = Checked::default();
    match read(dir, schema) {
        Ok(seeds) => {
            for (path, suite) in &seeds {
                if let Err(e) = inserts(schema, suite) {
                    out.problems.push(format!("{}: {e}", path.display()));
                }
                let world = &suite.world;
                let counts = world.records.iter().map(|(m, r)| (m.as_str(), r.len()));
                for (model, n) in counts.chain([(GRANT, world.grants.len())]) {
                    if n > 0 {
                        *out.records.entry(model.into()).or_default() += n;
                    }
                }
            }
        }
        Err(errors) => out.problems = errors,
    }
    *last = Some((of, out.clone()));
    out
}

/// What is wrong with the seeds written as fixtures.
pub fn problems(dir: &Path, schema: &Schema) -> Vec<String> {
    check(dir, schema).problems
}

/// The SQL that fills a `d` database, by seed file in the order they load:
/// that of the fixtures, and what is written by hand for it.
pub fn sql(dir: &Path, d: Dialect) -> Result<Vec<(String, String)>> {
    let mut out = db::sql_files(&dir.join("seeds").join(db::dialect_dir(d)));
    if !files(dir).is_empty() {
        let p = proton_core::project::load(dir)
            .with_context(|| format!("reading {}", dir.display()))?;
        let schema = p
            .schema
            .as_ref()
            .context("the seeds wait for the schema: `proton check` says what is wrong")?;
        let seeds = read(dir, schema).map_err(|errors| anyhow::anyhow!(errors.join("\n")))?;
        for (path, suite) in &seeds {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let text = render(schema, suite, d).with_context(|| format!("in seeds/{name}"))?;
            out.push((name.into_owned(), text));
        }
        out.sort();
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str) -> (PathBuf, Schema) {
        let dir = std::env::temp_dir().join(format!("proton_seeds_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("seeds")).unwrap();
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        std::fs::write(dir.join("proton.toml"), "runtime = \"atom\"\n").unwrap();
        std::fs::write(
            dir.join("schema/app.cedarschema"),
            r#"@tenant entity Shop { admin: Role };
               entity Note in [Shop] { shop: Shop, owner: Human, title: String, pinned?: Bool };"#,
        )
        .unwrap();
        let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
        (dir, schema)
    }

    #[test]
    fn a_seed_becomes_sql_for_each_database() {
        let (dir, schema) = project("sql");
        std::fs::write(
            dir.join("seeds/0001_shop.toml"),
            r#"[fixtures]
            Shop = [{ id = 1, name = "Acme", alias = "acme" }]
            Human = [{ id = 16, name = "Ada", alias = "ada", tenant = 1 }]
            Membership = [{ id = 1, shop = 1, principal = "human:16", roles = ["admin"] }]"#,
        )
        .unwrap();
        // A later file may point at the records of an earlier one.
        std::fs::write(
            dir.join("seeds/0002_notes.toml"),
            r#"[fixtures]
            Note = [{ id = 2, shop = 1, owner = 16, title = "Ada's", pinned = true }]"#,
        )
        .unwrap();
        // SQL written by hand is for its database alone, in its place.
        std::fs::create_dir_all(dir.join("seeds/postgres")).unwrap();
        std::fs::write(dir.join("seeds/postgres/0001_z.sql"), "SELECT 1;").unwrap();
        assert_eq!(problems(&dir, &schema), [""; 0]);
        let lite = sql(&dir, Dialect::Sqlite).unwrap();
        let pg = sql(&dir, Dialect::Postgres).unwrap();
        let listed = list(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        let names = |of: &[(String, String)]| of.iter().map(|f| f.0.clone()).collect::<Vec<_>>();
        assert_eq!(names(&lite), ["0001_shop.toml", "0002_notes.toml"]);
        assert_eq!(
            names(&pg),
            ["0001_shop.toml", "0001_z.sql", "0002_notes.toml"]
        );
        assert_eq!(
            listed
                .iter()
                .map(|s| (s.file.as_str(), s.only))
                .collect::<Vec<_>>(),
            [
                ("seeds/0001_shop.toml", None),
                ("seeds/0002_notes.toml", None),
                ("seeds/postgres/0001_z.sql", Some(Dialect::Postgres)),
            ]
        );
        let notes = &lite[1].1;
        assert!(notes.contains(
            "(x'00000000000040008000000000000002', x'00000000000040008000000000000010', 1, x'00000000000040008000000000000001', 'Ada''s')"
        ), "{notes}");
        let shop = &pg[0].1;
        assert!(
            shop.contains("'00000000-0000-4000-8000-000000000010', 'human'"),
            "{shop}"
        );
        assert!(shop.contains("ARRAY['admin']::text[]"), "{shop}");
    }

    #[test]
    fn a_seed_points_only_at_records_seeds_hold() {
        let (dir, schema) = project("dangling");
        std::fs::write(
            dir.join("seeds/0001_shop.toml"),
            r#"[fixtures]
            Shop = [{ id = 1, name = "Acme", alias = "acme" }]
            Note = [
              { id = 2, shop = 3, owner = 16, title = "Lost" },
              { id = 3, shop = 1, owner = 16 },
            ]
            Human = [{ id = 16, name = "Ada", alias = "ada", tenant = 1 }]
            [[grant]]
            grant = "viewer"
            principal = "human:17"
            resource = "Note:3""#,
        )
        .unwrap();
        let errors = problems(&dir, &schema);
        assert!(sql(&dir, Dialect::Sqlite).is_err());
        assert_eq!(
            errors,
            [
                "seeds/0001_shop.toml: Note#2.shop is Shop#3, which no seed holds",
                "seeds/0001_shop.toml: Note#3 leaves out `title`",
                "seeds/0001_shop.toml: a grant names Human#17, which no seed holds",
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The SQL loads into the tables Proton makes. Needs Docker:
    /// `cargo test -p proton-cli -- --ignored`.
    #[test]
    #[ignore]
    fn postgres_takes_the_sql() {
        let (dir, _) = project("pg");
        std::fs::write(
            dir.join("seeds/0001_shop.toml"),
            r#"[fixtures]
            Shop = [{ id = 1, name = "Acme", alias = "acme" }]
            Human = [{ id = 16, name = "Ada", alias = "ada", tenant = 1 }]
            Membership = [{ id = 1, shop = 1, principal = "human:16", roles = ["admin"] }]
            Note = [{ id = 2, shop = 1, owner = 16, title = "Ada's", pinned = true }]
            [[grant]]
            grant = "viewer"
            principal = "human:16"
            resource = "Note:2"
            [[generate]]
            model = "Human"
            count = 30
            [[generate]]
            model = "Membership"
            each = "principal"
            count = 1
            fields = { roles = ["admin", []] }
            [[generate]]
            model = "Note"
            count = 2500
            fields = { pinned = { share = 0.5 } }
            [[generate]]
            grant = "viewer"
            resource = "Note"
            principal = "Human"
            each = "principal"
            count = 3"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("schema/app.cedar"),
            r#"@grant("viewer")
               permit (principal in ?principal, action == Action::"read", resource is Note in ?resource);"#,
        )
        .unwrap();
        let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
        let Checked { problems, records } = check(&dir, &schema);
        assert_eq!(problems, [""; 0]);
        assert_eq!(
            records,
            BTreeMap::from(
                [
                    ("Grant", 94),
                    ("Human", 31),
                    ("Membership", 31),
                    ("Note", 2501),
                    ("Shop", 1)
                ]
                .map(|(m, n)| (m.to_string(), n))
            )
        );
        let sql = sql(&dir, Dialect::Postgres).unwrap().remove(0).1;
        let ddl = proton_core::sql::ddl(&schema, Dialect::Postgres);
        let mut sb = crate::pg::PgSandbox::new(None, &ddl).unwrap();
        sb.batch(&sql).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

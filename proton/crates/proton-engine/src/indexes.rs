//! The indexes of a project's tables: why the model gives each one, the
//! migration that builds it, and whether the database has it. Those written
//! by hand, in a migration or straight into the database, are there too.

use crate::migrations::{File, Migrations};
use proton_core::advise;
use proton_core::sql::{self, Origin};
use proton_core::Schema;

/// An index as a database has it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Found {
    pub table: String,
    pub name: String,
    /// What it is on, as [`on`] writes it.
    pub on: String,
    pub unique: bool,
    /// It holds a `UNIQUE` constraint, so the database named it.
    pub constraint: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Row {
    pub table: String,
    /// The model of the table; `None` for a table that only a migration makes.
    pub model: Option<String>,
    /// `None` for a `UNIQUE` constraint.
    pub name: Option<String>,
    pub on: String,
    pub unique: bool,
    /// Why the model has it; `None` when the model does not.
    pub origin: Option<Origin>,
    /// What a declared index is for: the access rules, or a reference.
    pub used: Vec<String>,
    /// The migration that builds it, of those there are.
    pub file: Option<String>,
    /// The next migration drops it.
    pub leaves: bool,
    /// Whether the database has it, when there is one to ask.
    pub found: Option<bool>,
}

/// What an index is on, from its statement or constraint: `(a, b)`, with
/// its method unless that is the usual one, and its condition.
pub fn on(sql: &str) -> String {
    let rest = sql.split_once(" ON ").map_or(sql, |(_, rest)| rest);
    let rest = match rest.split_once(" USING ") {
        Some((_, how)) => how.strip_prefix("btree ").unwrap_or(how),
        None => rest.find('(').map_or(rest, |i| &rest[i..]),
    };
    rest.trim()
        .trim_end_matches(';')
        .replace('"', "")
        .replace(" public.", " ")
}

/// A name as SQL writes it, without its schema and quotes.
fn bare(name: &str) -> String {
    let last = name.rsplit('.').next().unwrap_or(name);
    last.trim_matches(['"', ';', ',']).to_string()
}

/// The statements of a script, without its comments.
fn statements(text: &str) -> Vec<String> {
    let code = text.lines().map(|l| {
        // Not a `--` inside a string.
        let mut dashes = l.match_indices("--").map(|(i, _)| i);
        let end = dashes.find(|i| l[..*i].matches('\'').count() % 2 == 0);
        &l[..end.unwrap_or(l.len())]
    });
    let code = code.collect::<Vec<_>>().join("\n");
    code.split(';')
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .collect()
}

/// `words` without the ones of `skip` it starts with.
fn after<'a>(mut words: &'a [&'a str], skip: &[&str]) -> &'a [&'a str] {
    while let Some((w, rest)) = words.split_first() {
        if !skip.iter().any(|s| w.eq_ignore_ascii_case(s)) {
            break;
        }
        words = rest;
    }
    words
}

/// The indexes there are once every migration ran, each with the file that
/// builds it.
fn built(files: &[File]) -> Vec<(Found, String)> {
    let mut out: Vec<(Found, String)> = Vec::new();
    for f in files {
        for s in statements(&f.text) {
            let words: Vec<&str> = s.split(' ').collect();
            let is = |at: usize, w: &str| words.get(at).is_some_and(|x| x.eq_ignore_ascii_case(w));
            let unique = is(1, "UNIQUE");
            if is(0, "CREATE") && is(1 + usize::from(unique), "INDEX") {
                let skip = ["CONCURRENTLY", "IF", "NOT", "EXISTS"];
                let rest = after(&words[2 + usize::from(unique)..], &skip);
                let (Some(name), Some(table)) = (
                    rest.first(),
                    after(&rest[1.min(rest.len())..], &["ON", "ONLY"]).first(),
                ) else {
                    continue;
                };
                let found = Found {
                    table: bare(table.split('(').next().unwrap_or_default()),
                    name: bare(name),
                    on: on(&s),
                    unique,
                    constraint: false,
                };
                // `IF NOT EXISTS` leaves the one there is.
                if !out.iter().any(|(o, _)| o.name == found.name) {
                    out.push((found, f.name.clone()));
                }
            } else if is(0, "DROP") && is(1, "INDEX") {
                for n in after(&words[2..], &["CONCURRENTLY", "IF", "EXISTS"]) {
                    out.retain(|(o, _)| o.name != bare(n));
                }
            } else if is(0, "DROP") && is(1, "TABLE") {
                for n in after(&words[2..], &["IF", "EXISTS"]) {
                    out.retain(|(o, _)| o.table != bare(n));
                }
            } else if is(0, "ALTER") {
                let rest = after(&words[2.min(words.len())..], &["IF", "EXISTS", "ONLY"]);
                let [from, rename, to, name] = rest else {
                    continue;
                };
                if !(rename.eq_ignore_ascii_case("RENAME") && to.eq_ignore_ascii_case("TO")) {
                    continue;
                }
                for (o, _) in &mut out {
                    let named = match is(1, "INDEX") {
                        true => &mut o.name,
                        false => &mut o.table,
                    };
                    if *named == bare(from) {
                        *named = bare(name);
                    }
                }
            }
        }
    }
    out
}

/// Every index of the model and of the migrations, table by table.
pub fn list(schema: &Schema, m: &Migrations) -> Vec<Row> {
    let mut built = built(&m.files);
    let mut out: Vec<Row> = Vec::new();
    let now = advise::all(schema, m.dialect);
    for ix in sql::indexes(schema, m.dialect) {
        let at = built
            .iter()
            .position(|(b, _)| Some(&b.name) == ix.name.as_ref());
        let used = match &ix.origin {
            Origin::Declared(fields) => advise::without(schema, &now, &ix.model, fields, m.dialect)
                .into_iter()
                .map(|a| a.reason)
                .collect(),
            _ => Vec::new(),
        };
        // A constraint comes with its table, or waits for a migration.
        let waits = |c: &str| m.pending.iter().any(|p| p.sql.contains(c));
        let file = match &ix.name {
            Some(_) => at.map(|at| built.remove(at).1),
            None if waits(&ix.sql) => None,
            None => m
                .files
                .iter()
                .find(|f| f.text.contains(&ix.sql))
                .map(|f| f.name.clone()),
        };
        out.push(Row {
            on: on(&ix.sql),
            unique: ix.name.is_none() || ix.sql.starts_with("CREATE UNIQUE"),
            table: ix.table,
            model: Some(ix.model),
            name: ix.name,
            origin: Some(ix.origin),
            used,
            file,
            leaves: false,
            found: None,
        });
    }
    for (b, file) in built {
        let name = sql::ident(&b.name);
        let drop = format!("DROP INDEX {name};");
        let rename = format!("ALTER INDEX {name} RENAME");
        let leaves = |c: &proton_core::migrate::Change| {
            !c.commented && (c.sql == drop || c.sql.starts_with(&rename))
        };
        let row = Row {
            leaves: m.pending.iter().any(leaves),
            file: Some(file),
            ..stray(&out, b)
        };
        insert(&mut out, row);
    }
    out
}

/// Say which of the `rows` the database has, and add those only it has on
/// their tables.
pub fn compare(rows: &mut Vec<Row>, db: &[Found]) {
    let same = |r: &Row, f: &Found| match &r.name {
        Some(n) => *n == f.name,
        None => f.constraint && r.table == f.table && r.on == f.on,
    };
    for r in rows.iter_mut() {
        r.found = Some(db.iter().any(|f| same(r, f)));
    }
    let only: Vec<Found> = db
        .iter()
        .filter(|f| rows.iter().any(|r| r.table == f.table))
        .filter(|f| !rows.iter().any(|r| same(r, f)))
        .cloned()
        .collect();
    for f in only {
        let row = Row {
            found: Some(true),
            ..stray(rows, f)
        };
        insert(rows, row);
    }
}

/// The row of an index that the model does not have.
fn stray(rows: &[Row], f: Found) -> Row {
    Row {
        model: rows
            .iter()
            .find(|r| r.table == f.table)
            .and_then(|r| r.model.clone()),
        table: f.table,
        name: Some(f.name),
        on: f.on,
        unique: f.unique,
        origin: None,
        used: Vec::new(),
        file: None,
        leaves: false,
        found: None,
    }
}

/// After the others of its table.
fn insert(rows: &mut Vec<Row>, row: Row) {
    let at = rows.iter().rposition(|r| r.table == row.table);
    rows.insert(at.map_or(rows.len(), |i| i + 1), row);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{self, Conn};
    use proton_core::sql::Dialect;
    use std::path::Path;

    fn project(dir: &Path, indexes: &str) -> Schema {
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        std::fs::write(dir.join("proton.toml"), "runtime = \"atom\"\n").unwrap();
        let schema = format!(
            "@tenant entity Shop {{ name: String, @creator admin: Role, member: Role }};
             @soft_delete(\"gone\") @unique(\"title, size\") {indexes}
             entity Item in [Shop] {{ shop: Shop, owner: Human, @unique title: String, size: Long }};
             entity Part in [Item] {{ item: Item, @unique code: String }};"
        );
        std::fs::write(dir.join("schema/app.cedarschema"), schema).unwrap();
        std::fs::write(
            dir.join("schema/app.cedar"),
            "permit (principal, action == Action::\"read\", resource is Item) when { resource.owner == principal };",
        )
        .unwrap();
        let p = proton_core::project::load(dir).unwrap();
        p.schema.unwrap_or_else(|| panic!("{:?}", p.diagnostics))
    }

    fn check(d: Dialect, mut c: Conn) {
        let dir = std::env::temp_dir().join(format!("proton-indexes-{d:?}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let load = |s: &Schema| crate::migrations::load(&dir, s, d).unwrap();
        let s = project(&dir, "@indexes(\"shop, owner; size\")");
        let row = |rows: &[Row], on: &str| {
            let of = |r: &&Row| ["item", "part"].contains(&&*r.table) && r.on.starts_with(on);
            let found = rows.iter().find(of);
            found.unwrap_or_else(|| panic!("{on}: {rows:#?}")).clone()
        };

        // Before a migration has them.
        let rows = list(&s, &load(&s));
        assert!(rows.iter().all(|r| r.file.is_none() && !r.leaves));
        let of = |fields: &[&str]| fields.iter().map(|f| f.to_string()).collect::<Vec<_>>();
        let (owner, size) = (row(&rows, "(shop_id, owner_id)"), row(&rows, "(size)"));
        assert_eq!(owner.origin, Some(Origin::Declared(of(&["shop", "owner"]))));
        assert!(owner.used[0].contains("the read rule of Item"), "{owner:?}");
        assert_eq!((size.used.len(), size.unique), (0, false));
        let title = row(&rows, "(title, shop_id) WHERE");
        assert_eq!(title.origin, Some(Origin::Unique(of(&["title"]))));
        assert!(matches!(
            row(&rows, "(item_id)").origin,
            Some(Origin::Automatic(_))
        ));

        // The migrations build them all, and the database has them.
        load(&s).write(&dir, &s, "").unwrap();
        let by_hand = "-- CREATE INDEX no ON item (id);\n\
             CREATE INDEX old ON item (size, title); -- why; not\n\
             CREATE UNIQUE INDEX IF NOT EXISTS \"mine\" ON \"item\"(\"title\", size);\n\
             DROP INDEX old;\n";
        let folder = dir.join("migrations").join(db::dialect_dir(d));
        std::fs::write(folder.join("0002_mine.sql"), by_hand).unwrap();
        c.applied().unwrap();
        for (name, text) in db::sql_files(&folder) {
            c.apply(&name, &text).unwrap();
        }
        c.batch("CREATE INDEX stray ON part (code, id)").unwrap();
        let mut rows = list(&s, &load(&s));
        compare(&mut rows, &c.indexes().unwrap());
        let lost: Vec<_> = rows.iter().filter(|r| r.found != Some(true)).collect();
        assert!(lost.is_empty(), "{lost:#?}");
        let named = |n: &str| rows.iter().find(|r| r.name.as_deref() == Some(n)).cloned();
        assert!(named("no").is_none() && named("old").is_none());
        let mine = named("mine").unwrap();
        assert_eq!((mine.on.as_str(), mine.unique), ("(title, size)", true));
        assert_eq!(mine.file.as_deref(), Some("0002_mine.sql"));
        let stray = named("stray").unwrap();
        assert_eq!((stray.origin, stray.file), (None, None));
        let strangers = rows.iter().filter(|r| r.origin.is_none()).count();
        assert_eq!(strangers, 2, "{rows:#?}");
        let files = rows
            .iter()
            .filter(|r| r.file.as_deref() == Some("0001_init.sql"));
        assert_eq!(files.count(), rows.len() - 2);

        // One that the model gives up goes with the next migration.
        let s = project(&dir, "@indexes(\"shop, owner\")");
        let gone = row(&list(&s, &load(&s)), "(size)");
        assert_eq!((gone.leaves, gone.origin), (true, None));
        load(&s).write(&dir, &s, "less").unwrap();
        assert!(!list(&s, &load(&s)).iter().any(|r| r.on == "(size)"));
        c.drop_scratch();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn follows_indexes_from_the_model_to_sqlite() {
        check(Dialect::Sqlite, db::memory().unwrap());
    }

    /// Needs Docker: `cargo test -p atom-cli -- --ignored`.
    #[test]
    #[ignore]
    fn follows_indexes_from_the_model_to_postgres() {
        check(Dialect::Postgres, db::scratch_pg().unwrap());
    }

    #[test]
    fn an_index_follows_its_table_and_its_name() {
        let file = |text: &str| File {
            name: "1.sql".into(),
            text: text.into(),
            edited: false,
        };
        let names = |text: &str| -> Vec<String> {
            let all = built(&[file(text)]).into_iter();
            all.map(|(f, _)| format!("{}.{}", f.table, f.name))
                .collect()
        };
        let made = "CREATE INDEX CONCURRENTLY a ON public.t USING gin (x);";
        assert_eq!(names(made), ["t.a"]);
        assert_eq!(
            names(&format!("{made} ALTER INDEX a RENAME TO b;")),
            ["t.b"]
        );
        assert_eq!(
            names(&format!("{made} ALTER TABLE t RENAME TO u;")),
            ["u.a"]
        );
        assert!(names(&format!("{made} DROP TABLE IF EXISTS t;")).is_empty());
        assert_eq!(on(made), "gin (x)");
    }
}

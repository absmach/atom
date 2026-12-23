//! `@materialize`: for a model whose read rule takes deep paths (references
//! of references, member lists), who may read each record is kept in an
//! access table, `<table>_access (record_id, principal_kind, principal_id)`,
//! and its list query becomes one indexed lookup in it.
//!
//! The table is filled by the model's own read filter, with the caller
//! replaced by every principal and the roles read from the membership table,
//! so it holds exactly what the rule allows. Triggers on every table the
//! rule reads refresh it after each write: a full refresh, simple and
//! always right, at a cost that grows with records times principals.
//! Rules that read `context.now` cannot be stored, since the answer changes
//! with time alone.

use crate::diag::Diagnostic;
use crate::list::substitute;
use crate::policy::{Action, Pred, Target, Term};
use crate::schema::{FieldType, Model, Schema, Scope};
use crate::sql::{self, ident, kind_column, Dialect};
use std::fmt::Write as _;

pub fn access_table(m: &Model) -> String {
    format!("{}_access", m.table)
}

/// Problems with `@materialize` on the compiled schema.
pub fn problems(schema: &Schema) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let membership = schema
        .models
        .values()
        .find(|m| m.membership)
        .and_then(crate::rls::membership_columns);
    for m in schema.models.values().filter(|m| m.materialize) {
        let at = |d: Diagnostic| d.at(m.name.clone());
        if !matches!(m.scope, Scope::Tenant { .. }) || membership.is_none() {
            out.push(at(Diagnostic::new(
                "P0120",
                format!(
                    "@materialize on {} needs a model inside the tenant, and a tenant with roles",
                    m.name
                ),
            )
            .help("access is stored per member of the tenant")));
        }
        let rule = m.access.action(Action::Read);
        if rule.is_none() {
            out.push(at(Diagnostic::new(
                "P0121",
                format!("{} has no read rule to materialize", m.name),
            )));
        }
        if rule
            .into_iter()
            .flat_map(|r| r.allow.iter().chain(r.deny.iter()))
            .any(reads_now)
        {
            out.push(at(Diagnostic::new("P0122", format!("the read rule of {} reads context.now, so its answer changes with time and cannot be stored", m.name))
                .help("drop @materialize, or move the time condition out of the read rule")));
        }
    }
    out
}

fn reads_now(p: &Pred) -> bool {
    fn term(t: &Term) -> bool {
        match t {
            Term::Now | Term::Clock { .. } => true,
            Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => term(lhs) || term(rhs),
            _ => false,
        }
    }
    match p {
        Pred::And { args } | Pred::Or { args } => args.iter().any(reads_now),
        Pred::Not { arg } => reads_now(arg),
        Pred::Cmp { lhs, rhs, .. } => term(lhs) || term(rhs),
        Pred::InList { term: t, .. } => term(t),
        Pred::In { elem, .. } => term(elem),
        _ => false,
    }
}

/// The statements that rebuild the access table of `m`.
pub fn refresh(schema: &Schema, m: &Model, d: Dialect) -> String {
    let Some((mt, (tc, pc, rc, sc))) = schema
        .models
        .values()
        .find(|x| x.membership)
        .and_then(|x| crate::rls::membership_columns(x).map(|c| (x, c)))
    else {
        return String::new();
    };
    let Scope::Tenant { field } = &m.scope else {
        return String::new();
    };
    let tenant = format!("t.{}", ident(&m.fields[field].column));
    let active = sc
        .map(|c| format!(" AND mm.{} = 'active'", ident(&c)))
        .unwrap_or_default();
    let membership = format!(
        "FROM {} mm{{roles}} WHERE mm.{} = {tenant} AND mm.{} = p.kind AND mm.{} = p.id{active}",
        ident(&mt.table),
        ident(&tc),
        ident(&kind_column(&pc)),
        ident(&pc)
    );
    let filter = sql::filter_on(schema, &m.name, &Target::Action(Action::Read), None, d, "t");
    let filter = substitute(&filter, |name| {
        Some(match name {
            "caller" => "p.id".into(),
            "caller_kind" => "p.kind".into(),
            "tenant" => tenant.clone(),
            role if role.starts_with("role_") => {
                let r = &role[5..];
                let holders: Vec<String> = schema
                    .roles
                    .iter()
                    .filter(|h| schema.role_closure(&[h.to_string()]).contains(r))
                    .map(|h| format!("'{}'", h.replace('\'', "''")))
                    .collect();
                let (from, value) = match d {
                    Dialect::Sqlite => (format!(", json_each(mm.{}) x", ident(&rc)), "x.value"),
                    Dialect::Postgres => (
                        format!(", jsonb_array_elements_text(mm.{}::jsonb) x(v)", ident(&rc)),
                        "x.v",
                    ),
                };
                format!(
                    "EXISTS (SELECT 1 {} AND {value} IN ({}))",
                    membership.replace("{roles}", &from),
                    holders.join(", ")
                )
            }
            _ => return None,
        })
    });
    let principals: Vec<String> = schema
        .principal_models()
        .filter_map(|p| {
            Some(format!(
                "SELECT '{}' AS kind, id FROM {}",
                p.principal.as_ref()?.as_str(),
                ident(&p.table)
            ))
        })
        .collect();
    let acc = ident(&access_table(m));
    format!(
        "DELETE FROM {acc};\nINSERT INTO {acc} (record_id, principal_kind, principal_id)\nSELECT t.id, p.kind, p.id\nFROM {} t CROSS JOIN ({}) p\nWHERE EXISTS (SELECT 1 {}) AND ({filter});",
        ident(&m.table),
        principals.join(" UNION ALL "),
        membership.replace("{roles}", "")
    )
}

/// The tables the read rule of `m` reads: its own, the membership table,
/// the records its paths reach and the join tables of its member lists.
fn watched(schema: &Schema, m: &Model) -> Vec<String> {
    fn path(schema: &Schema, from: &Model, segs: &[String], out: &mut Vec<String>) {
        let mut cur = from;
        for seg in segs {
            match cur.fields.get(seg).map(|f| &f.ty) {
                Some(FieldType::Ref { target }) => {
                    cur = &schema.models[target];
                    out.push(cur.table.clone());
                }
                Some(FieldType::Many { through, .. }) => {
                    out.push(schema.models[through].table.clone())
                }
                _ => {}
            }
        }
    }
    let mut out = vec![m.table.clone()];
    out.extend(
        schema
            .models
            .values()
            .filter(|x| x.membership)
            .map(|x| x.table.clone()),
    );
    if let Some(r) = m.access.action(Action::Read) {
        for p in r.allow.iter().chain(r.deny.iter()) {
            let mut read = Default::default();
            p.paths(&mut read);
            read.iter().for_each(|segs| path(schema, m, segs, &mut out));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The access tables, their triggers and a first refresh, for every
/// `@materialize` model; empty when there are none.
pub fn script(schema: &Schema, d: Dialect) -> String {
    let mut s = String::new();
    for m in schema.models.values().filter(|m| m.materialize) {
        let acc = access_table(m);
        let a = ident(&acc);
        let _ = writeln!(
            s,
            "-- Who may read each {}, kept by triggers.\nCREATE TABLE IF NOT EXISTS {a} (\n  record_id {int} NOT NULL,\n  principal_kind TEXT NOT NULL,\n  principal_id {int} NOT NULL,\n  PRIMARY KEY (principal_kind, principal_id, record_id)\n);",
            m.name,
            int = match d {
                Dialect::Sqlite => "INTEGER",
                Dialect::Postgres => "BIGINT",
            }
        );
        let refresh = refresh(schema, m, d);
        match d {
            Dialect::Sqlite => {
                for t in watched(schema, m) {
                    for ev in ["INSERT", "UPDATE", "DELETE"] {
                        let name = ident(&format!("{acc}_{t}_{}", ev.to_lowercase()));
                        let _ = writeln!(s, "DROP TRIGGER IF EXISTS {name};\nCREATE TRIGGER {name} AFTER {ev} ON {} BEGIN\n{refresh}\nEND;", ident(&t));
                    }
                }
            }
            Dialect::Postgres => {
                let f = ident(&format!("{acc}_refresh"));
                let _ = writeln!(s, "CREATE OR REPLACE FUNCTION {f}() RETURNS trigger LANGUAGE plpgsql AS $$\nBEGIN\n{refresh}\nRETURN NULL;\nEND $$;");
                for t in watched(schema, m) {
                    let _ = writeln!(
                        s,
                        "DROP TRIGGER IF EXISTS {a} ON {t};\nCREATE TRIGGER {a} AFTER INSERT OR UPDATE OR DELETE ON {t} FOR EACH STATEMENT EXECUTE FUNCTION {f}();",
                        t = ident(&t)
                    );
                }
            }
        }
        let _ = writeln!(s, "{refresh}");
    }
    s
}

#[cfg(test)]
mod tests {
    use crate::schema::{compile, Source};

    fn codes(models: &str, policies: &str) -> Vec<&'static str> {
        let c = compile(&[
            Source {
                name: "t.cedarschema".into(),
                text: models.into(),
            },
            Source {
                name: "t.cedar".into(),
                text: policies.into(),
            },
        ]);
        c.diagnostics.iter().map(|d| d.code).collect()
    }

    /// Every table that the read rule looks at makes the stored access anew,
    /// one that it reads only to add up a number too.
    #[test]
    fn follows_every_table_the_rule_reads() {
        let source = |name: &str, text: &str| Source {
            name: name.into(),
            text: text.into(),
        };
        let c = compile(&[
            source(
                "t.cedarschema",
                "@tenant entity Org { name: String, member: Role };
                 entity Plan { org: Org, room: Long };
                 @materialize entity Doc { org: Org, plan: Plan, size: Long };",
            ),
            source(
                "t.cedar",
                r#"permit (principal, action == Action::"read", resource is Doc)
                   when { principal in resource.org.member && resource.size + resource.plan.room > 5 };"#,
            ),
        ]);
        let s = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let watched = super::watched(&s, &s.models["Doc"]);
        assert!(watched.contains(&"plan".to_string()), "{watched:?}");
    }

    #[test]
    fn refuses_what_cannot_be_stored() {
        let models = r#"
            @tenant
            entity Org { name: String, member: Role };
            @materialize
            entity Doc { org: Org, until: Long };
        "#;
        assert!(codes(models, r#"permit (principal, action == Action::"read", resource is Doc) when { principal in resource.org.member };"#).is_empty());
        let timed = codes(
            models,
            r#"permit (principal, action == Action::"read", resource is Doc) when { resource.until > context.now };"#,
        );
        assert_eq!(timed, ["P0122"]);
        let global = codes("@tenant\nentity Org { name: String, member: Role };\n@materialize @global\nentity Tag { name: String };", r#"permit (principal, action == Action::"read", resource is Tag);"#);
        assert_eq!(global, ["P0120"]);
    }
}

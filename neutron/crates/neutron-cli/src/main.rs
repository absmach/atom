mod report;
mod sandbox;
mod studio;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use neutron_core::project::{self, Project};
use neutron_core::verify::{Status, Verifier};
use neutron_core::Schema;
use neutron_z3::Z3;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Neutron: compile TOML schemas with CEL access rules, and prove what the
/// rules allow.
#[derive(Parser)]
#[command(name = "neutron", version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Compile the schema and report problems.
    Check {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Prove the built-in and declared properties.
    Prove {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
        /// Show the SMT-LIB script of each check.
        #[arg(long)]
        smt: bool,
        /// Show proved checks too.
        #[arg(long, short)]
        verbose: bool,
    },
    /// Who can do what, per role, computed by the solver.
    Matrix {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Semantic diff: which requests gain or lose access between two versions.
    Diff {
        old: PathBuf,
        new: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Run access.tests.toml through the evaluator (and SQLite with --sql).
    Test {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Also run every case through the generated SQL on SQLite.
        #[arg(long)]
        sql: bool,
        /// Show the decision trace of every case.
        #[arg(long, short)]
        verbose: bool,
        #[arg(long)]
        json: bool,
    },
    /// Explain one decision against the test fixtures.
    Explain {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Caller, for example user:10.
        #[arg(long)]
        caller: String,
        #[arg(long)]
        tenant: Option<i64>,
        #[arg(long)]
        model: String,
        #[arg(long)]
        id: i64,
        #[arg(long, default_value = "read")]
        action: String,
        #[arg(long)]
        field: Option<String>,
    },
    /// Print generated SQL: tables, and the row filter for each action.
    Sql {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long, default_value = "postgres")]
        dialect: String,
        /// Fold roles in, as if the caller held exactly this role.
        #[arg(long = "as")]
        as_role: Option<String>,
        /// Only tables, no filters.
        #[arg(long)]
        ddl: bool,
    },
    /// Open Neutron Studio in the browser: diagram, proofs, matrix, SQL.
    Studio {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long, default_value_t = 4321)]
        port: u16,
    },
    /// Print the generated Cedar schema and policies.
    Cedar {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Write `schema.cedarschema` and `policies.cedar` into this folder.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Print the compiled Schema IR as JSON.
    Ir {
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn load(dir: &Path) -> Result<Project> {
    project::load(dir).with_context(|| format!("reading {}", dir.display()))
}

/// Load and fail on diagnostics, printing them.
fn schema_of(p: &Project) -> Result<&Schema> {
    if !p.diagnostics.is_empty() {
        for d in &p.diagnostics {
            eprintln!("{d}\n");
        }
        bail!("{} problem(s) in {}", p.diagnostics.len(), p.root.display());
    }
    p.schema.as_ref().context("no schema")
}

fn run(cli: Cli) -> Result<bool> {
    let z3 = Z3::default();
    match cli.cmd {
        Cmd::Check { dir, json } => {
            let p = load(&dir)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&p.diagnostics)?);
                return Ok(p.diagnostics.is_empty());
            }
            let schema = schema_of(&p)?;
            report::summary(schema);
            Ok(true)
        }
        Cmd::Studio { dir, port } => {
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(studio::serve(dir, port))?;
            Ok(true)
        }
        Cmd::Cedar { dir, out } => {
            let p = load(&dir)?;
            let c = &schema_of(&p)?.cedar;
            match out {
                Some(o) => {
                    std::fs::create_dir_all(&o)?;
                    std::fs::write(o.join("schema.cedarschema"), &c.schema)?;
                    std::fs::write(o.join("policies.cedar"), &c.policies)?;
                    println!(
                        "wrote {}/schema.cedarschema and policies.cedar",
                        o.display()
                    );
                }
                None => println!("{}\n{}", c.schema, c.policies),
            }
            Ok(true)
        }
        Cmd::Ir { dir } => {
            let p = load(&dir)?;
            println!("{}", serde_json::to_string_pretty(schema_of(&p)?)?);
            Ok(true)
        }
        Cmd::Prove {
            dir,
            json,
            smt,
            verbose,
        } => {
            let p = load(&dir)?;
            let schema = schema_of(&p)?;
            let v = Verifier::new(schema, &z3);
            let mut findings = v.builtins();
            findings.extend(v.properties(&p.props));
            if json {
                println!("{}", serde_json::to_string_pretty(&findings)?);
            } else {
                report::findings(&findings, verbose, smt);
            }
            Ok(findings
                .iter()
                .all(|f| matches!(f.status, Status::Proved | Status::Skipped)))
        }
        Cmd::Matrix { dir, json } => {
            let p = load(&dir)?;
            let schema = schema_of(&p)?;
            let m = Verifier::new(schema, &z3).matrix();
            if json {
                println!("{}", serde_json::to_string_pretty(&m)?);
            } else {
                report::matrix(&m);
            }
            Ok(true)
        }
        Cmd::Diff { old, new, json } => {
            let po = load(&old)?;
            let pn = load(&new)?;
            let so = schema_of(&po)?;
            let sn = schema_of(&pn)?;
            let findings = Verifier::new(sn, &z3).diff(so);
            if json {
                println!("{}", serde_json::to_string_pretty(&findings)?);
            } else {
                report::diff(&findings);
            }
            Ok(true)
        }
        Cmd::Sql {
            dir,
            dialect,
            as_role,
            ddl,
        } => {
            let p = load(&dir)?;
            let schema = schema_of(&p)?;
            let Some(d) = neutron_core::sql::Dialect::parse(&dialect) else {
                bail!("dialect is sqlite or postgres");
            };
            println!("{}", neutron_core::sql::ddl(schema, d));
            if ddl {
                return Ok(true);
            }
            let roles = as_role.map(|r| schema.role_closure(&[r]));
            for m in schema.models.values().filter(|m| !m.access.is_empty()) {
                for a in neutron_core::policy::Action::ALL {
                    let t = neutron_core::policy::Target::Action(a);
                    println!("-- {} {}", m.name, a.as_str());
                    println!(
                        "{};
",
                        neutron_core::sql::select(schema, &m.name, &t, roles.as_ref(), d)
                    );
                }
            }
            Ok(true)
        }
        Cmd::Test {
            dir,
            sql,
            verbose,
            json,
        } => {
            let p = load(&dir)?;
            let schema = schema_of(&p)?;
            let Some(suite) = &p.suite else {
                bail!("no access.tests.toml in {}", dir.display());
            };
            let results = neutron_core::cases::run(schema, suite);
            if sql {
                let sb = sandbox::Sandbox::new(schema)?;
                sb.load(schema, suite)?;
                let rows = sb.run(schema, suite)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&rows)?);
                    return Ok(rows
                        .iter()
                        .all(|r| r.sql_allowed == r.eval_allowed && r.eval_allowed == r.expect));
                }
                report::cases(&results, verbose);
                let mut ok = true;
                for r in &rows {
                    if r.sql_allowed != r.eval_allowed {
                        ok = false;
                        println!(
                            "\x1b[31m✗ SQL and evaluator disagree on case {}\x1b[0m\n{}",
                            r.index + 1,
                            r.sql
                        );
                    }
                }
                if ok {
                    println!(
                        "SQLite agrees with the evaluator on all {} cases",
                        rows.len()
                    );
                }
                return Ok(ok && results.iter().all(|r| r.passed));
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&results)?);
            } else {
                report::cases(&results, verbose);
            }
            Ok(results.iter().all(|r| r.passed))
        }
        Cmd::Explain {
            dir,
            caller,
            tenant,
            model,
            id,
            action,
            field,
        } => {
            let p = load(&dir)?;
            let schema = schema_of(&p)?;
            let suite = p.suite.clone().unwrap_or_default();
            let Some(req) =
                neutron_core::cases::request(schema, &suite.world, &caller, tenant, suite.now)
            else {
                bail!("caller must look like user:10 or device:3");
            };
            let Some(a) = neutron_core::policy::Action::parse(&action) else {
                bail!("action is read, create, update or delete");
            };
            if !schema.models.contains_key(&model) {
                bail!("unknown model `{model}`");
            }
            let ev = neutron_core::eval::Evaluator::new(schema, &suite.world, &req);
            let target = match field {
                Some(f) => {
                    let fa = if a == neutron_core::policy::Action::Read {
                        neutron_core::policy::FieldAction::Read
                    } else {
                        neutron_core::policy::FieldAction::Update
                    };
                    neutron_core::policy::Target::Field(f, fa)
                }
                None => neutron_core::policy::Target::Action(a),
            };
            let d = match &target {
                neutron_core::policy::Target::Field(f, fa) => ev.decide_field(&model, f, *fa, id),
                neutron_core::policy::Target::Action(a) => ev.decide(&model, *a, id),
            };
            let engine = neutron_core::cedar::Engine::new(schema).map_err(anyhow::Error::msg)?;
            let ent = neutron_core::eval::Ent {
                model: model.clone(),
                id,
            };
            let c = engine.decide(schema, &suite.world, &req, &ent, &target);
            println!(
                "caller {}#{} in tenant {:?}, member: {}, roles: {:?}\n",
                req.caller.model, req.caller.id, req.tenant, req.member, req.roles
            );
            println!("{}\n", report::cedar_line(&c));
            print!("{}", d.trace.render());
            Ok(true)
        }
    }
}

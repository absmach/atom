use proton_core::sql::Dialect;
use proton_engine::CLI;
use proton_engine::{
    clients, draft, drift, explain, mcp, migrations, new, on_database, report, reset, run as app,
    sandbox, seeds, ui, update as newest, waiting,
};

use anyhow::{anyhow, bail, Context, Result};
use clap::builder::{PossibleValue, PossibleValuesParser, TypedValueParser};
use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;
use proton_core::project::Project;
use proton_core::verify::{Status, Verifier};
use proton_core::Schema;
use proton_engine::new::GUIDES;
use proton_harness::launch::AGENTS;
use proton_z3::Z3;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Start an app on Atom, check and prove its access rules, run it and
/// release it.
#[derive(Parser)]
#[command(name = CLI, version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start a project in a new folder: a small app that runs as it is, and
    /// an AGENTS.md for whichever coding agent goes on with it.
    New {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Only what every app needs, with this model as its tenant:
        /// `Library`, `Clinic`. It takes the place of the example, unless that
        /// was changed.
        #[arg(long)]
        tenant: Option<String>,
    },
    /// Print a guide to writing a project, for you or a coding agent.
    Guide {
        #[arg(value_parser = GUIDES.map(|g| g.0))]
        name: String,
    },
    /// Check the sample data in seeds/NNNN_name.toml, which holds [fixtures]
    /// and [[grant]] as a tests file does, and [[generate]] blocks for many
    /// records: each file against the schema, and every reference must point
    /// at a record of that file or an earlier one.
    Seeds {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Print the SQL that loads them: postgres or sqlite.
        #[arg(long, value_name = "DIALECT", value_parser = dialect())]
        sql: Option<Dialect>,
    },
    /// Compile the schema and report problems.
    Check {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
        /// Also check that the migration files still give the tables Cedar
        /// describes (drift), for every dialect that has migrations.
        #[arg(long)]
        migrations: bool,
        /// Also compare a running database with the model: its address, as in
        /// Atom's DATABASE_URL. Only reads it.
        #[arg(long, value_name = "URL")]
        database: Option<String>,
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
        /// Keep the counterexample of this check as a test: its records and
        /// its request go to access.tests.toml. The test fails until the
        /// rules are fixed.
        #[arg(long, value_name = "CHECK")]
        keep: Option<String>,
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
        /// Keep the example of this change as a test in access.tests.toml of
        /// the new version. It expects the old answer.
        #[arg(long, value_name = "CHANGE")]
        keep: Option<String>,
    },
    /// Write the next SQL migration into migrations/<dialect>/: the table
    /// changes since the last one. Edit the files as you need; row filters
    /// stay generated.
    Migrate {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// postgres or sqlite. Default: the database in proton.toml.
        #[arg(long, value_parser = dialect())]
        dialect: Option<Dialect>,
        /// What the migration does, for its file name.
        #[arg(long, default_value = "")]
        name: String,
        /// Write nothing: list the pending changes and the files changed by
        /// hand; fails when there are pending changes.
        #[arg(long)]
        check: bool,
        /// Replace the migration files with one that creates the tables as
        /// they stand, once the model has settled.
        #[arg(long)]
        squash: bool,
        /// Write a draft: a last migration that follows the model at each
        /// `migrate` (and in Studio and `run`) until --finish.
        #[arg(long, conflicts_with_all = ["squash", "check", "concurrent_indexes"])]
        draft: bool,
        /// Make the draft a migration like the others.
        #[arg(long, conflicts_with_all = ["squash", "check", "draft", "concurrent_indexes"])]
        finish: bool,
        /// Remove the draft; its changes wait for a migration again.
        #[arg(long, conflicts_with_all = ["squash", "check", "draft", "finish", "concurrent_indexes"])]
        discard: bool,
        /// Build indexes on tables that exist already while they are written
        /// to, in a migration of their own (PostgreSQL only).
        #[arg(long, conflicts_with_all = ["squash", "check"])]
        concurrent_indexes: bool,
        /// With --squash or --discard: files changed by hand too, losing the
        /// edits.
        #[arg(long)]
        force: bool,
        /// Write nothing: say which migrations a running database lacks, what
        /// each blocks and for about how long. The database's address, as in
        /// Atom's DATABASE_URL. Only reads it.
        #[arg(long, value_name = "URL", conflicts_with_all = ["squash", "check", "draft", "finish", "discard", "concurrent_indexes"])]
        database: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// The project's development database.
    Db {
        #[command(subcommand)]
        cmd: DbCmd,
    },
    /// The screens of the app's UI (ui/screens.toml).
    Ui {
        #[command(subcommand)]
        cmd: UiCmd,
    },
    /// Run the app: Atom on this folder and the project's database (made
    /// from the migrations and seeds when there is none), and Atom's console. Atom starts again when the schema, policies or migrations
    /// change. For development: everyone signs in with the same password.
    Run {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Build the database anew first.
        #[arg(long)]
        fresh: bool,
        /// Show the app's UI as it is built for production, not live.
        #[arg(long)]
        built: bool,
        /// Agree to the other services the project's compose.yaml starts, as
        /// it is now.
        #[arg(long)]
        accept_services: bool,
        /// Print what Atom and the console print.
        #[arg(long, short)]
        verbose: bool,
    },
    /// Whether the project may go out: what changed since a Git revision in
    /// access, checks, tables and the API, and whether every test and proof
    /// holds. Wider access, or weaker checks, wait until a person agrees with
    /// --approve, which writes access.approved.toml to commit. Fails when
    /// something is in the way.
    Release {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// What is out now: a tag, branch or commit.
        #[arg(long, value_name = "REVISION")]
        base: Option<String>,
        /// Agree to the changes it lists, and to no later ones.
        #[arg(long, requires = "base")]
        approve: bool,
        /// The database it goes out on: postgres, which `atom deploy` runs, or
        /// sqlite. Without it, the one in proton.toml.
        #[arg(long = "for", value_name = "DATABASE", value_parser = dialect())]
        on: Option<Dialect>,
        #[arg(long)]
        json: bool,
    },
    /// Write what runs the app in production with Docker Compose to deploy/:
    /// PostgreSQL, Atom on the project, and the UI behind Caddy. It checks
    /// that the PostgreSQL migrations follow the model, and makes the
    /// secrets once, in deploy/.env.
    Deploy {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Where to write the files; a folder of the project.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Where the UI's build puts its files, inside ui/.
        #[arg(long, default_value = "dist")]
        ui_out: String,
        /// Optional parts of Atom the app leaves out on purpose, which Atom
        /// in production would otherwise refuse it for: files, pki,
        /// check (ATOM_APP_WITHOUT).
        #[arg(long, value_delimiter = ',')]
        without: Vec<String>,
        /// Accept the access that is wider than what a person last agreed to.
        #[arg(long)]
        accept_wider: bool,
    },
    /// Sign in to Atom Cloud, in your browser. Git then pushes and pulls the
    /// code of the apps there without asking for a password.
    Login {
        /// The cloud's address. Without it, ATOM_CLOUD_URL, the one of last
        /// time, or the one on this machine.
        url: Option<String>,
        /// Only print the address to open.
        #[arg(long)]
        no_browser: bool,
    },
    /// End the sign-in to Atom Cloud on this machine.
    Logout,
    /// Keep the project's code in Atom Cloud. Commit and push with git, or in
    /// Studio.
    Cloud {
        #[command(subcommand)]
        cmd: CloudCmd,
    },
    /// Have a coding agent work on the project without a window, check what it
    /// did, and undo it.
    Agent {
        #[command(subcommand)]
        cmd: AgentCmd,
    },
    /// Serve the project to Atom Studio in a browser on this machine.
    Serve {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// 0 takes any free port.
        #[arg(long, default_value_t = 0)]
        port: u16,
    },
    /// Run access.tests.toml through the evaluator (and SQLite with --sql,
    /// Postgres with --pg), and have Atom make its calls, in Docker.
    Test {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Also run every case through the generated SQL on SQLite.
        #[arg(long)]
        sql: bool,
        /// Also run every case through the generated SQL on Postgres: a
        /// local Docker container, or the server at --pg-url.
        #[arg(long)]
        pg: bool,
        #[arg(long, value_name = "URL")]
        pg_url: Option<String>,
        /// Leave out the calls to operations. Otherwise they fail where Docker
        /// or the image of Atom is missing.
        #[arg(long)]
        no_calls: bool,
        /// Show the decision trace of every case.
        #[arg(long, short)]
        verbose: bool,
        #[arg(long)]
        json: bool,
    },
    /// Draw random worlds from the schema and compare Cedar, the evaluator and the
    /// generated SQL on every caller, record and action (SQLite, or Postgres
    /// with --pg).
    Fuzz {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// How many worlds to draw.
        #[arg(long, default_value_t = 20)]
        worlds: usize,
        /// In how many of them every list is compared too, page by page: this
        /// takes most of the time.
        #[arg(long, default_value_t = 1)]
        lists: usize,
        /// The first world's seed; a reported difference names its seed.
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long)]
        pg: bool,
        #[arg(long, value_name = "URL")]
        pg_url: Option<String>,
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
        /// postgres or sqlite. Default: the database in proton.toml.
        #[arg(long, value_parser = dialect())]
        dialect: Option<Dialect>,
        /// Fold roles in, as if the caller held exactly this role.
        #[arg(long = "as")]
        as_role: Option<String>,
        /// Only tables, no filters.
        #[arg(long)]
        ddl: bool,
    },
    /// Print the list query for a model: the records a caller may read,
    /// filtered, sorted, paged and joined without revealing hidden fields.
    List {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        model: String,
        /// postgres or sqlite. Default: the database in proton.toml.
        #[arg(long, value_parser = dialect())]
        dialect: Option<Dialect>,
        /// `field op value`, e.g. `status = active`, `budget > 1000`,
        /// `owner is_null`; repeatable.
        #[arg(long = "filter")]
        filters: Vec<String>,
        /// Sort by this field; prefix with `-` for descending.
        #[arg(long)]
        sort: Option<String>,
        /// Words to find in the text the caller may read.
        #[arg(long)]
        search: Option<String>,
        /// Reference fields to join; repeatable.
        #[arg(long = "join")]
        joins: Vec<String>,
        /// Return only these fields; repeatable.
        #[arg(long = "field")]
        fields: Vec<String>,
        #[arg(long)]
        limit: Option<u32>,
        /// Fold roles in, as if the caller held exactly this role.
        #[arg(long = "as")]
        as_role: Option<String>,
        /// `candidates` (the default): start from what the caller holds;
        /// `plain`: check the read rule on the records in order. Both list
        /// the same.
        #[arg(long, default_value = "candidates")]
        strategy: String,
        /// Print the count query too.
        #[arg(long)]
        count: bool,
        #[arg(long)]
        json: bool,
    },
    /// Print the access tables of the @materialize models, with their
    /// triggers and a first refresh.
    Materialize {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// postgres or sqlite. Default: the database in proton.toml.
        #[arg(long, value_parser = dialect())]
        dialect: Option<Dialect>,
    },
    /// Print the Postgres row-level security script. On Atom: what one other
    /// database login may read, as the caller it names. On Proton alone: a
    /// policy per table and action, the field rules as a trigger and a view.
    Rls {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// On Atom: the database login that reads, such as `reporting`.
        #[arg(long, value_name = "LOGIN")]
        to: Option<String>,
    },
    /// The indexes the row filters and list queries lean on that the schema
    /// does not declare yet, with the reason for each, and conditions that
    /// many rules repeat where one could say them.
    Advise {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Print the app's API as OpenAPI, with its own models, for a server of
    /// yours in any language to make a client from: it calls Atom with a
    /// token. `ui prepare` writes the one for the app's own UI.
    Openapi {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Where Atom answers your server.
        #[arg(long, default_value = "http://localhost:8080")]
        server: String,
    },
    /// Write the app's typed clients, one file each, to the places that
    /// proton.toml names: `[clients]` with `typescript = "ui/src/atom.ts"` or
    /// `go = "server/atom/atom.go"`. `check` and `run` write them too, when
    /// the models change.
    Client {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Write nothing, and fail when one is not as the models are: for CI.
        #[arg(long)]
        check: bool,
    },
    /// Print the generated Cedar schema and policies, for another Cedar
    /// engine: they refuse everything until it has checked the tenant.
    Cedar {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Write `schema.cedarschema` and `policies.cedar` into this folder.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Serve the project's tools to coding agents over MCP (stdio).
    Mcp {
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
    /// Print the compiled Schema IR as JSON.
    Ir {
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
    /// Install the newest release in place of this one, with Atom's image of
    /// that version, close every open Studio, and offer to update the plugin
    /// of the coding agents on this machine. An app in production stays as it
    /// is until you deploy it again.
    Update {
        /// Only say whether there is a newer one.
        #[arg(long, conflicts_with = "agents")]
        check: bool,
        /// Only the plugin of the coding agents.
        #[arg(long)]
        agents: bool,
        /// Update the plugin without asking.
        #[arg(long, short)]
        yes: bool,
    },
    /// Print what completes these commands in your shell. The installer puts
    /// it where the shell looks.
    Completions { shell: Shell },
}

#[derive(Subcommand)]
enum UiCmd {
    /// Suggest the screens from the models and from who may do what, and
    /// write them to ui/screens.toml for you to change.
    Plan {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Replace the file when there is one, losing its changes.
        #[arg(long)]
        force: bool,
        #[arg(long)]
        json: bool,
    },
    /// Check ui/screens.toml against the models and the rules: buttons Atom
    /// would refuse, forms that miss a required field, and what the rules
    /// allow that no screen is for.
    Check {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Give the app a UI in ui/ that runs and shows every planned screen, with
    /// ui/AGENTS.md, which tells an agent how to make it the app's own. Run it
    /// again when the models or the screens change.
    Prepare {
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
    /// Open each screen in a browser as a seeded person of each role, and
    /// compare what they see with the plan and with what Atom allows them.
    /// Needs Chrome, Chromium or Edge. Pictures go to .proton/ui/.
    Test {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Only this screen, by its id; `sign-in` is the sign-in page.
        #[arg(long)]
        screen: Vec<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum DbCmd {
    /// Wipe the project's development database, apply every migration and load
    /// every seed file: the one `run` and Studio use, in Studio's
    /// Postgres container, or .proton/atom.sqlite when proton.toml has
    /// `database = "sqlite"`. When a file fails, the old database stays.
    Reset {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
    },
}

/// What `println!` panics with when whoever read the output went away.
fn closed_pipe(panic: &(dyn std::any::Any + Send)) -> bool {
    panic
        .downcast_ref::<String>()
        .is_some_and(|m| m.starts_with("failed printing to stdout") && m.contains("Broken pipe"))
}

fn main() -> ExitCode {
    let say = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !closed_pipe(info.payload()) {
            say(info);
        }
    }));
    // `sql app | head`: it ends there, and still cleans up behind it,
    // such as the database a test started.
    let done = std::panic::catch_unwind(|| run(Cli::parse())).unwrap_or_else(|panic| {
        if closed_pipe(&*panic) {
            std::process::exit(141);
        }
        std::panic::resume_unwind(panic)
    });
    match done {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn update(check: bool, only_agents: bool, yes: bool) -> Result<bool> {
    if only_agents {
        return update_agents(yes);
    }
    let found = newest::find()?;
    let Some(version) = &found.newest else {
        println!("{} is the newest release", found.current);
        return if check { Ok(true) } else { update_agents(yes) };
    };
    println!("{version} is out; this is {}", found.current);
    if let Some(how) = found.by_hand {
        println!("To update: {how} ({})", newest::PAGE);
        return Ok(true);
    }
    if check {
        println!("`{CLI} update` installs it");
        return Ok(true);
    }
    // It ends with the agents, by the program it installed.
    let alone = newest::alone()?;
    newest::install(&alone, version, yes)?;
    let open = newest::studios::open(&alone.prefix).len();
    if open > 0 {
        println!("Closing Atom Studio, which is open ({open})");
        for pid in newest::studios::close(&alone.prefix) {
            println!("still open: close it yourself (process {pid})");
        }
    }
    Ok(true)
}

/// Nothing when no agent has an older plugin.
fn update_agents(yes: bool) -> Result<bool> {
    let stale = newest::agents::stale();
    if stale.is_empty() {
        return Ok(true);
    }
    println!("Coding agents on this machine have an older plugin:");
    for s in &stale {
        println!("  {}", s.what);
    }
    if !yes && !says_yes("Update it?") {
        println!("Left as it is. `{CLI} update --agents` updates it");
        return Ok(true);
    }
    let mut all = true;
    for s in &stale {
        match newest::agents::refresh(s) {
            Ok(()) => println!("done: {}", s.what),
            Err(e) => {
                eprintln!("not done: {}: {e:#}", s.what);
                all = false;
            }
        }
    }
    println!("Start the agents again to use it.");
    Ok(all)
}

/// Asked on the terminal itself, as the installer may be read from a pipe.
/// Nobody to ask is no, and so is `ATOM_ASK=no`.
fn says_yes(question: &str) -> bool {
    use std::io::{BufRead as _, Write as _};
    if std::env::var_os("ATOM_ASK").is_some_and(|a| a == "no") {
        return false;
    }
    let mut open = std::fs::OpenOptions::new();
    let Ok(mut terminal) = open.read(true).write(true).open("/dev/tty") else {
        return false;
    };
    let mut answer = String::new();
    write!(terminal, "{question} [Y/n] ").is_ok()
        && std::io::BufReader::new(terminal)
            .read_line(&mut answer)
            .is_ok_and(|n| n > 0)
        && matches!(answer.trim().to_lowercase().as_str(), "" | "y" | "yes")
}

#[derive(Subcommand)]
enum CloudCmd {
    /// Who is signed in, where the project's code is, and what is not
    /// committed or pushed yet.
    Status {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Keep the project's code in an app's repository. Makes the project a git
    /// repository if it is none, and adds a remote. Without an app, lists
    /// those you may choose from.
    Connect {
        /// `workspace/app`, as in the app's address.
        #[arg(value_name = "WORKSPACE/APP")]
        app: Option<String>,
        /// Add the app to the workspace first, with this name.
        #[arg(long, value_name = "NAME", requires = "app")]
        new: Option<String>,
        #[arg(long, short = 'C', default_value = ".")]
        dir: PathBuf,
    },
    /// Gives git what it signs in with. Git calls it.
    #[command(hide = true)]
    Credential { what: String },
}

fn login(url: Option<String>, no_browser: bool) -> Result<bool> {
    use proton_engine::cloud::{self, login::Login};
    let login = Login::begin(&url.unwrap_or_else(cloud::address))?;
    if no_browser || open::that_detached(&login.address).is_err() {
        println!("open this in a browser on this machine:");
    } else {
        println!("finish signing in in your browser. If none opened, go to:");
    }
    println!("{}", login.address);
    let kept = login.wait(&std::sync::atomic::AtomicBool::new(false))?;
    let who = match kept.name.as_str() {
        "" => String::new(),
        name => format!(" as {name}"),
    };
    println!("\x1b[32m✓\x1b[0m signed in to {}{who}", kept.url);
    let here = cloud::code::state(Path::new("."));
    if Path::new("proton.toml").exists() && here.is_ok_and(|s| s.remote.is_none()) {
        println!("`{CLI} cloud connect` keeps this project's code there");
    }
    Ok(true)
}

fn logout() -> Result<bool> {
    match proton_engine::cloud::login::logout()? {
        None => println!("nobody was signed in"),
        Some((url, true)) => println!("signed out of {url}"),
        Some((url, false)) => println!(
            "signed out here, but {url} did not hear of it: end it there too, on your profile \
             under what acts for you"
        ),
    }
    Ok(true)
}

fn cloud(cmd: CloudCmd) -> Result<bool> {
    use proton_engine::cloud::{self, code};
    match cmd {
        CloudCmd::Status { dir, json } => {
            let is = code::state(&dir)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&is)?);
                return Ok(true);
            }
            match (&is.cloud, is.name.as_str()) {
                (None, _) => println!("not signed in: `{CLI} login`"),
                (Some(url), "") => println!("signed in to {url}"),
                (Some(url), name) => println!("signed in to {url} as {name}"),
            }
            match (&is.remote, &is.within) {
                (Some(r), _) => println!("code: {}/{} in {}", r.workspace, r.app, r.cloud),
                (None, Some(top)) => println!("a folder of the git repository {top}"),
                (None, None) => println!("not connected to an app: `{CLI} cloud connect`"),
            }
            if is.repository {
                println!(
                    "branch {}: {} changed since the last commit, {} to push, {} to pull",
                    is.branch.as_deref().unwrap_or("(none)"),
                    is.changed,
                    is.ahead,
                    is.behind
                );
            }
            Ok(true)
        }
        CloudCmd::Connect { app, new, dir } => {
            let Some(app) = app else {
                let all = cloud::workspaces()?;
                if all.is_empty() {
                    println!(
                        "you are in no workspace yet: start one at {}",
                        cloud::address()
                    );
                }
                for w in &all {
                    let add = if w.may_add {
                        ""
                    } else {
                        " (you may not add apps)"
                    };
                    println!("{}{add}", w.name);
                    for a in &w.apps {
                        let read = if a.may_push { "" } else { ", only to read" };
                        println!("  {}/{}  {}{read}", w.name, a.slug, a.name);
                    }
                }
                println!("`{CLI} cloud connect <workspace>/<app>` takes one of them,");
                println!("`{CLI} cloud connect <workspace>/<app> --new <name>` adds one");
                return Ok(true);
            };
            let (workspace, slug) = app
                .split_once('/')
                .context("name the app as `workspace/app`")?;
            let is = code::connect(&dir, workspace, slug, new.as_deref())?;
            let remote = is.remote.context("the project has no remote")?;
            println!(
                "\x1b[32m✓\x1b[0m connected to {workspace}/{slug}. When your work is committed: \
                 git push -u {} {}",
                remote.name,
                is.branch.as_deref().unwrap_or("main")
            );
            Ok(true)
        }
        CloudCmd::Credential { what } => {
            let answer = code::credential(&what, std::io::stdin().lock());
            if answer.is_err() {
                // Or git would ask for a password that nobody has.
                println!("quit=1");
            }
            print!("{}", answer?);
            Ok(true)
        }
    }
}

#[derive(Subcommand)]
enum AgentCmd {
    /// Run one turn: the agent works, Proton checks, and what fails goes back
    /// to the agent a few times. Exits with 0 when it is done, 1 when checks
    /// still fail, 2 when it could not begin, 3 when the agent failed, 4 when
    /// it took too long, 5 when a person has to accept or undo it, and 130
    /// when it was stopped.
    Run {
        /// What it is asked. May be left out with --continue.
        prompt: Option<String>,
        #[arg(long, short = 'C', default_value = ".")]
        dir: PathBuf,
        /// opencode, pi, claude or codex.
        #[arg(long, default_value = "opencode", value_parser = AGENTS.map(|a| a.1))]
        agent: String,
        /// As the agent names it; else the one it is set to.
        #[arg(long)]
        model: Option<String>,
        /// Go on with the conversation of this turn, or of the last one.
        #[arg(long = "continue", value_name = "TURN", num_args = 0..=1)]
        after: Option<Option<u64>>,
        /// How often what fails goes back.
        #[arg(long, default_value_t = 3)]
        repairs: u32,
        /// For all of it, the checks too.
        #[arg(long, default_value_t = 30)]
        minutes: u64,
        /// Print each event as a line of JSON.
        #[arg(long)]
        json: bool,
    },
    /// The turns taken, the newest first.
    Turns {
        #[arg(default_value = ".")]
        dir: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Put every file back as it was before the last turn.
    Undo {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Files changed since, too.
        #[arg(long)]
        force: bool,
    },
    /// Agree to what the last turn did, when it waits for that.
    Accept {
        #[arg(default_value = ".")]
        dir: PathBuf,
    },
    /// What a turn that was interrupted left, and who changed each file.
    /// Changes nothing unless told what to put back.
    Recover {
        #[arg(default_value = ".")]
        dir: PathBuf,
        /// Put back what is surely the turn's.
        #[arg(long, conflicts_with_all = ["only", "all", "again"])]
        yes: bool,
        /// Put back these files, by their path in the project.
        #[arg(long, num_args = 1.., conflicts_with_all = ["all", "again"])]
        only: Vec<String>,
        /// Put back every file not as it was before the turn.
        #[arg(long, conflicts_with = "again")]
        all: bool,
        /// Undo the last recovery: the files are as they were before it.
        #[arg(long)]
        again: bool,
        #[arg(long)]
        json: bool,
    },
}

fn agent(cmd: AgentCmd) -> Result<bool> {
    use proton_harness::event::{Event, Outcome};
    use proton_harness::store::{Choose, Evidence, Status, Store};
    use proton_harness::turn::{self, Request};
    let store = |dir: PathBuf| -> Result<Store> {
        let dir = dir
            .canonicalize()
            .with_context(|| format!("reading {}", dir.display()))?;
        Ok(Store::of(&dir))
    };
    let last = |store: &Store| {
        let done = |t: &proton_harness::store::Turn| t.status != Status::Undone;
        store
            .turns()
            .into_iter()
            .find(done)
            .context("no turn was taken here")
    };
    match cmd {
        AgentCmd::Run {
            prompt,
            dir,
            agent,
            model,
            after,
            repairs,
            minutes,
            json,
        } => {
            let store = store(dir)?;
            let after = match after {
                Some(Some(id)) => Some(id),
                Some(None) => Some(last(&store)?.id),
                None => None,
            };
            let prompt = match (prompt, after) {
                (Some(p), _) => p,
                (None, Some(_)) => "Go on with what you were doing.".into(),
                (None, None) => bail!("say what the agent has to do"),
            };
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.spawn({
                let stop = stop.clone();
                async move {
                    if stop_signal().await.is_ok() {
                        stop.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
            let checks = proton_engine::agent::Checks::new(store.dir());
            let request = Request {
                model: model.as_deref(),
                after,
                repairs,
                within: Some(std::time::Duration::from_secs(minutes * 60)),
                ..Request::new(&agent, &prompt)
            };
            let mut outcome = Outcome::Failed;
            let tools = proton_engine::agent::tools()?;
            turn::run(&store, &tools, &checks, &request, &stop, &mut |e| {
                if let Event::End { outcome: o } = e {
                    outcome = *o;
                }
                if json {
                    println!("{}", serde_json::to_string(e).unwrap_or_default());
                } else {
                    report::agent(e);
                }
            })?;
            let code = match outcome {
                Outcome::Done => return Ok(true),
                Outcome::Failing => return Ok(false),
                Outcome::Failed => 3,
                Outcome::OutOfTime => 4,
                Outcome::Waiting => 5,
                Outcome::Stopped => 130,
            };
            // The agent has ended, and the turn is kept.
            std::process::exit(code)
        }
        AgentCmd::Turns { dir, json } => {
            let store = store(dir)?;
            store.settle()?;
            let turns = store.turns();
            if json {
                println!("{}", serde_json::to_string_pretty(&turns)?);
                return Ok(true);
            }
            for t in turns {
                let status = serde_json::to_value(t.status)?;
                let status = status["ended"].as_str().or(status.as_str());
                let status = status.unwrap_or_default().replace('_', " ");
                let asked = t.prompt.lines().next().unwrap_or_default();
                println!("{:>4}  {:<11}  {:<8}  {asked}", t.id, status, t.agent);
            }
            Ok(true)
        }
        AgentCmd::Undo { dir, force } => {
            let store = store(dir)?;
            for (path, _) in store.undo(last(&store)?.id, force)? {
                println!("put back {path}");
            }
            Ok(true)
        }
        AgentCmd::Accept { dir } => {
            let store = store(dir)?;
            let turn = store.accept(last(&store)?.id)?;
            println!("accepted turn {}", turn.id);
            accept_reviewed(store.dir(), &turn.held)?;
            Ok(true)
        }
        AgentCmd::Recover {
            dir,
            yes,
            only,
            all,
            again,
            json,
        } => {
            let store = store(dir)?;
            store.settle()?;
            if again {
                let turn = store
                    .turns()
                    .into_iter()
                    .find(|t| t.status != Status::Undone);
                let id = match turn {
                    Some(t) if t.status == Status::Recovered => t.id,
                    // Recovered whole, a turn reads as undone.
                    _ => store.turns().first().context("no turn was taken here")?.id,
                };
                for path in store.unrecover(id)? {
                    println!("as before the recovery: {path}");
                }
                return Ok(true);
            }
            let turn = last(&store)?;
            let choose = match (yes, all, only.is_empty()) {
                (true, _, _) => Some(Choose::Surely),
                (_, true, _) => Some(Choose::All),
                (_, _, false) => Some(Choose::Only(&only)),
                _ => None,
            };
            let Some(choose) = choose else {
                let plan = store.recovery(turn.id)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&plan)?);
                    return Ok(true);
                }
                if plan.is_empty() {
                    println!("every file is as it was before turn {}", turn.id);
                    return Ok(true);
                }
                println!("Files not as they were before turn {}:\n", turn.id);
                for d in &plan {
                    let why = match d.evidence {
                        Evidence::Turns => "the turn's",
                        Evidence::ChangedSince => "the turn's, changed since",
                        Evidence::Later => "changed after the turn",
                        Evidence::Unknown => "not known",
                    };
                    let change = serde_json::to_value(d.change)?;
                    let mark = if d.restore { "*" } else { " " };
                    println!(
                        "  {mark} {:<8} {:<26} {}",
                        change.as_str().unwrap_or_default(),
                        why,
                        d.path
                    );
                }
                println!(
                    "\n--yes puts back what is marked *; --only <path>... the files named; \
                     --all every one. What they are now is kept, for --again."
                );
                return Ok(true);
            };
            let put = store.recover(turn.id, choose)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&put)?);
            } else {
                for d in &put {
                    println!("put back {}", d.path);
                }
            }
            Ok(true)
        }
    }
}

/// Whether a person agreed to who may do what in `dir`, or does so now.
fn agreed(dir: &Path, accept: bool) -> Result<bool> {
    use proton_engine::review;
    let Some(now) = review::review(dir)? else {
        println!(
            "who may do what was not compared: nobody accepted a state of this project on this \
             machine, in Studio or with `{CLI} agent accept`"
        );
        return Ok(true);
    };
    if now.held.is_empty() {
        return Ok(true);
    }
    for h in &now.held {
        println!("  {}", h.text);
    }
    if accept {
        review::accept(dir, Some(&now.id))?;
        println!("accepted");
        return Ok(true);
    }
    println!(
        "Nothing was written: nobody accepted this yet. Do so in Studio's Access under Changes, \
         or with --accept-wider."
    );
    Ok(false)
}

fn accept_reviewed(dir: &Path, agreed: &[String]) -> Result<()> {
    let more = proton_engine::review::accept_only(dir, agreed)?;
    if more.is_empty() {
        return Ok(());
    }
    println!("Not from this turn, and still to be accepted, in Studio's Access under Changes:");
    for h in more {
        println!("  {h}");
    }
    Ok(())
}

/// Wait for Ctrl-C, or to be asked to end.
async fn stop_signal() -> Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate())?;
        tokio::select! {
            r = tokio::signal::ctrl_c() => r?,
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    Ok(())
}

fn print_run(e: app::Event, verbose: bool) {
    use app::compose::{Said, FILE};
    use app::{database::PASSWORD, services::State, Event};
    match e {
        Event::Starting => println!("starting Atom"),
        Event::Database(what) => println!("database: {what}"),
        Event::Running(url) => println!("\x1b[32mrunning\x1b[0m at {url}"),
        Event::Kept(why) => {
            println!("\x1b[33mthe last version still runs\x1b[0m; the change does not: {why}");
        }
        Event::Failed(why) => println!("\x1b[31mnot running\x1b[0m: {why}"),
        Event::Console(url) => println!("console at {url}"),
        Event::UiStarting(false) => println!("starting the app's UI…"),
        Event::UiStarting(true) => println!("building the app's UI…"),
        Event::Canvas { .. } => {}
        Event::Ui(url) => println!("\x1b[32mthe app's UI\x1b[0m at {url}"),
        Event::NoUi(why) => println!("no UI of the app's own: {why}"),
        Event::Compose(Said::Taken) => {}
        Event::Compose(Said::Wrong(why)) => {
            println!("\x1b[33mthe app's other services\x1b[0m are left as they were: {why}");
        }
        Event::Compose(Said::Waits(offer)) => {
            let how = if offer.changed { "changed" } else { "is new" };
            println!(
                "\x1b[33m{FILE} {how}\x1b[0m and does not run before you agree to it, with \
                 `--accept-services`: it can reach any part of this machine it asks for"
            );
            for (name, of) in offer.services {
                println!("  {name}  {of}");
            }
        }
        Event::Services(all) => {
            for c in all {
                let at = c.ports.join(", ");
                match c.state {
                    State::Starting => println!("starting {}…", c.name),
                    State::Running => println!("\x1b[32m{} runs\x1b[0m {at}", c.name),
                    State::Done => println!("{} is done", c.name),
                    State::Unhealthy => println!("\x1b[31m{} is not healthy\x1b[0m", c.name),
                    State::Restarting => println!("\x1b[31m{} keeps ending\x1b[0m", c.name),
                    State::Failed(code) => {
                        println!("\x1b[31m{} ended\x1b[0m with code {code}", c.name);
                    }
                }
            }
        }
        Event::NoServices(why) => {
            println!("\x1b[31mthe app's other services do not run\x1b[0m: {why}");
        }
        Event::OldSeeds => println!(
            "\x1b[33mthe seeds changed\x1b[0m since the database was built, or were never loaded: \
             `--fresh` builds it anew with them, without what was done in it since"
        ),
        Event::People(people) => {
            println!("sign in with the password `{PASSWORD}` as");
            for p in people {
                println!("  {}  {}", p.identifier, p.summary("; "));
            }
        }
        Event::Seen(seen) => {
            println!("through the app's API");
            for line in seen.lines() {
                println!("  {line}");
            }
            for problem in seen.problems() {
                println!("  \x1b[33m{problem}\x1b[0m");
            }
        }
        Event::Log(line) if verbose => println!("  {line}"),
        Event::Log(_) => {}
    }
}

/// The drift of one dialect's migrations, one line per finding.
/// What Atom in production refuses the app for: a run lets it pass, so it
/// is said and does not fail the check.
fn print_production(schema: &proton_core::Schema) {
    let missing = proton_core::atom::for_production(schema);
    if missing.is_empty() {
        return;
    }
    println!(
        "\x1b[33m! Atom in production refuses this app until it declares {}:\x1b[0m",
        missing.len()
    );
    for r in &missing {
        println!("    {r}");
    }
    if (missing.iter()).any(|r| r.action == proton_core::atom::MANAGE_ACCESS) {
        println!(
            "  a record that is shared only with what it is in: declare manage_access on it, and \
             forbid it"
        );
    }
    let optional: Vec<&str> = (proton_core::atom::FEATURES.into_iter())
        .filter(|f| missing.iter().any(|r| r.feature() == Some(f)))
        .collect();
    if !optional.is_empty() {
        println!(
            "  what is optional can be left out on purpose: {CLI} deploy --without {}",
            optional.join(",")
        );
    }
}

/// Names both, for the help and for the shell to complete.
fn dialect() -> impl TypedValueParser<Value = Dialect> {
    let names = [
        PossibleValue::new("postgres").alias("pg"),
        PossibleValue::new("sqlite"),
    ];
    PossibleValuesParser::new(names).try_map(|n| Dialect::parse(&n).ok_or("postgres or sqlite"))
}

/// The project, to read. Its files stay as they are: only `check` and `run`
/// bring the clients up to date.
fn load(dir: &Path) -> Result<Project> {
    let p = proton_engine::operations::load(dir)
        .with_context(|| format!("reading {}", dir.display()))?;
    for (_, path, _) in clients::stale(&p) {
        eprintln!(
            "note: {} is not as the models are: `{CLI} check` writes it",
            path.display()
        );
    }
    Ok(p)
}

fn client(dir: &Path, check: bool) -> Result<bool> {
    let p = proton_engine::operations::load(dir)?;
    schema_of(&p)?;
    let all = clients::declared(dir).map_err(|d| anyhow!("{d}"))?;
    if all.is_empty() {
        bail!(
            "{}/proton.toml names no client. Add, for one or both:\n\n\
             [clients]\ntypescript = \"ui/src/atom.ts\"\ngo = \"server/atom/atom.go\"",
            dir.display()
        );
    }
    if check {
        let stale = clients::stale(&p);
        for (_, path, _) in &stale {
            println!(
                "{} is not as the models are: run `{CLI} client`",
                path.display()
            );
        }
        return Ok(stale.is_empty());
    }
    let wrote = clients::keep(&p)?;
    for (_, path) in all {
        let did = if wrote.contains(&path) {
            "wrote"
        } else {
            "as it was:"
        };
        println!("{did} {}", path.display());
    }
    Ok(true)
}

/// The schema alone: problems in the test or property files do not stop
/// what only needs the models (writing a migration while the tests already
/// name models still to come).
fn models_of(p: &Project) -> Result<&Schema> {
    let schema_problems: Vec<_> = p
        .diagnostics
        .iter()
        .filter(|d| {
            !matches!(
                d.file.as_deref(),
                Some("access.tests.toml" | "access.props.cedar")
            )
        })
        .collect();
    if !schema_problems.is_empty() || p.schema.is_none() {
        return schema_of(p);
    }
    for d in &p.diagnostics {
        eprintln!("warning: {d}\n");
    }
    p.schema.as_ref().context("no schema")
}

/// What is wrong with the seed files: those that do not fit the schema.
fn wrong_seeds(dir: &Path, p: &Project) -> Vec<String> {
    p.schema
        .as_ref()
        .map(|s| seeds::problems(dir, s))
        .unwrap_or_default()
}

/// The example of a check, kept as a test.
fn kept(
    p: &Project,
    findings: &[proton_core::verify::Finding],
    id: &str,
    json: bool,
) -> Result<bool> {
    let k = proton_engine::keep::keep(p, findings, id)?;
    let c = &k.case;
    if json {
        println!("{}", serde_json::to_string_pretty(&k)?);
    } else {
        println!(
            "kept in {}: {} may {}{} {}#{}: expect {}\nit fails until the rules say so: {CLI} test",
            k.file,
            c.caller,
            c.custom.as_deref().unwrap_or(c.action.as_str()),
            c.field
                .as_ref()
                .map(|f| format!(" .{f} of"))
                .unwrap_or_default(),
            c.model,
            c.id,
            c.expect
        );
    }
    Ok(true)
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
        Cmd::Check {
            dir,
            json,
            migrations,
            database,
        } => {
            let mut p = proton_engine::operations::open(&dir)?;
            p.diagnostics.extend(proton_engine::typecheck::problems(&p));
            let live = match (&p.schema, &database) {
                (Some(s), Some(url)) => Some(drift::check_database(s, url)?),
                _ => None,
            };
            let drift = match (&p.schema, migrations) {
                (Some(s), true) => [Dialect::Sqlite, Dialect::Postgres]
                    .into_iter()
                    .filter_map(|d| drift::check(&dir, s, d).transpose())
                    .collect::<Result<Vec<_>>>()?,
                _ => Vec::new(),
            };
            let found = drift.iter().map(|r| &r.findings);
            let drifted = (found.chain(live.iter().map(|(_, f)| f)).flatten()).any(|f| f.error);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "problems": p.diagnostics,
                        "drift": drift,
                        "database": live.as_ref().map(|(_, findings)| findings),
                        "seeds": wrong_seeds(&dir, &p),
                        "production": p.schema.as_ref().map(|s| {
                            proton_core::atom::for_production(s)
                                .iter()
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                        }),
                        "warnings": p.schema.as_ref().map(proton_core::atom::warnings),
                    }))?
                );
                return Ok(p.diagnostics.is_empty() && !drifted);
            }
            let schema = schema_of(&p)?;
            report::summary(schema);
            for r in &drift {
                report::drift(r);
            }
            if let Some((name, findings)) = &live {
                if findings.is_empty() {
                    println!("{name} has the tables Cedar describes");
                }
                for f in findings {
                    report::drift_finding(f, name);
                }
            }
            for s in wrong_seeds(&dir, &p) {
                println!("\x1b[33m! {s}\x1b[0m");
            }
            print_production(schema);
            for w in proton_core::atom::warnings(schema) {
                println!("\x1b[33m! {w}\x1b[0m");
            }
            Ok(!drifted)
        }
        Cmd::Db {
            cmd: DbCmd::Reset { dir, json },
        } => {
            // Its name says which project's database it is: `.` has none.
            let dir = dir
                .canonicalize()
                .with_context(|| format!("reading {}", dir.display()))?;
            let (_, filled) = reset::reset(&dir, load(&dir)?.database)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&filled)?);
            } else {
                println!("{}: {}", filled.database, filled.summary());
                for (table, n) in &filled.rows {
                    println!("  {table} {n}");
                }
            }
            Ok(true)
        }
        Cmd::Ui {
            cmd: UiCmd::Plan { dir, force, json },
        } => {
            let p = load(&dir)?;
            ui::plan::plan(&dir, schema_of(&p)?, force, json)
        }
        Cmd::Ui {
            cmd: UiCmd::Check { dir, json },
        } => {
            let p = load(&dir)?;
            ui::plan::check(&dir, schema_of(&p)?, json)
        }
        Cmd::Ui {
            cmd: UiCmd::Prepare { dir },
        } => {
            let p = load(&dir)?;
            let schema = schema_of(&p)?;
            for f in ui::prepare(&dir, schema, &ui::plan::matrix(schema))? {
                println!("wrote {}", f.display());
            }
            println!("`{CLI} run` shows the UI; ui/AGENTS.md says how to make it the app's own");
            Ok(true)
        }
        Cmd::Ui {
            cmd: UiCmd::Test { dir, screen, json },
        } => {
            let report = ui::test::test(&dir, &screen, Default::default(), &|s| {
                if !json {
                    println!("{s}");
                }
            })?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                ui::test::print(&report);
            }
            Ok(report.ok())
        }
        Cmd::Release {
            dir,
            base,
            approve,
            on,
            json,
        } => {
            let r = proton_engine::release::report(&dir, base.as_deref(), approve, on)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                report::release(&r);
            }
            Ok(r.ready)
        }
        Cmd::Deploy {
            dir,
            out,
            ui_out,
            without,
            accept_wider,
        } => {
            if !agreed(&dir, accept_wider)? {
                return Ok(false);
            }
            let out = out.unwrap_or_else(|| dir.join("deploy"));
            let w = proton_engine::deploy::write(&dir, &out, &ui_out, &without)?;
            for f in &w.wrote {
                println!("wrote {}", w.dir.join(f).display());
            }
            for f in &w.kept {
                println!("kept {} as it was", w.dir.join(f).display());
            }
            if !w.ui {
                println!("no UI of its own: Atom answers on port 8080");
            }
            if let Some(of) = &w.events_for {
                println!(
                    "`{of}` needs events: say where they go, as {}=amqp://… in {}",
                    proton_engine::deploy::EVENTS,
                    w.dir.join(".env").display()
                );
            }
            if !w.unset.is_empty() {
                println!(
                    "the app needs {}: set it in {}",
                    w.unset.join(", "),
                    w.dir.join(".env").display()
                );
            }
            println!(
                "then: cd {} && docker compose up -d --build",
                w.dir.display()
            );
            println!("/health/ready names the app it runs: this is {}", w.app);
            Ok(true)
        }
        Cmd::Run {
            dir,
            fresh,
            built,
            accept_services,
            verbose,
        } => {
            let options = app::Options {
                fresh,
                built,
                compose: match accept_services {
                    true => app::compose::Runs::Now,
                    false => app::compose::Runs::Agreed,
                },
            };
            let said = std::sync::Mutex::new(Vec::new());
            let runner = app::Runner::start(&dir, options, move |mut e| {
                // Only those that changed.
                if let (app::Event::Services(all), Ok(mut said)) = (&mut e, said.lock()) {
                    let now = all.clone();
                    all.retain(|c| !said.contains(c));
                    *said = now;
                }
                print_run(e, verbose);
            })?;
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(stop_signal())?;
            println!("stopping");
            drop(runner);
            Ok(true)
        }
        Cmd::Cedar { dir, out } => {
            let p = load(&dir)?;
            let (schema, policies) =
                proton_core::cedar::export(schema_of(&p)?).map_err(anyhow::Error::msg)?;
            match out {
                Some(o) => {
                    std::fs::create_dir_all(&o)?;
                    std::fs::write(o.join("schema.cedarschema"), schema)?;
                    std::fs::write(o.join("policies.cedar"), policies)?;
                    println!(
                        "wrote {}/schema.cedarschema and policies.cedar",
                        o.display()
                    );
                }
                None => println!("{schema}\n{policies}"),
            }
            Ok(true)
        }
        Cmd::List {
            dir,
            model,
            dialect,
            filters,
            sort,
            search,
            joins,
            fields,
            limit,
            as_role,
            strategy,
            count,
            json,
        } => {
            use proton_core::list::{self, Filter, ListQuery, Op, Sort, Value};
            let p = load(&dir)?;
            let schema = schema_of(&p)?;
            let d = dialect.unwrap_or(p.database);
            let value = |s: &str| match s.parse::<i64>() {
                Ok(i) => Value::Int(i),
                Err(_) if s == "true" || s == "false" => Value::Bool(s == "true"),
                Err(_) => Value::Text(s.trim_matches('\'').to_string()),
            };
            let mut fs = Vec::new();
            for f in &filters {
                let parts: Vec<&str> = f.split_whitespace().collect();
                let op = match parts.get(1).copied() {
                    Some("=") => Op::Eq,
                    Some("!=") => Op::Ne,
                    Some("<") => Op::Lt,
                    Some("<=") => Op::Le,
                    Some(">") => Op::Gt,
                    Some(">=") => Op::Ge,
                    Some("in") => Op::In,
                    Some("is_null") => Op::IsNull,
                    Some("not_null") => Op::NotNull,
                    _ => bail!("a filter is `field op value`, with op one of = != < <= > >= in is_null not_null"),
                };
                let rest = parts.get(2..).unwrap_or_default().join(" ");
                fs.push(Filter {
                    field: parts[0].to_string(),
                    op,
                    value: (!rest.is_empty() && op != Op::In).then(|| value(&rest)),
                    values: if op == Op::In {
                        rest.split(',').map(|v| value(v.trim())).collect()
                    } else {
                        Vec::new()
                    },
                    filters: Vec::new(),
                });
            }
            let q = ListQuery {
                model,
                filters: fs,
                search,
                sort: sort.map(|s| Sort {
                    desc: s.starts_with('-'),
                    field: s.trim_start_matches('-').to_string(),
                }),
                joins,
                fields,
                related: Vec::new(),
                sets: Vec::new(),
                limit,
                after: None,
            };
            let roles = as_role.map(|r| schema.role_closure(&[r]));
            let strategy = match strategy.as_str() {
                "candidates" => list::Strategy::Candidates,
                "plain" => list::Strategy::Plain,
                other => anyhow::bail!("unknown strategy `{other}`: candidates or plain"),
            };
            let l = list::list_using(schema, &q, roles.as_ref(), None, d, strategy)
                .map_err(anyhow::Error::msg)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&l)?);
            } else {
                println!("{}", l.sql);
                if count {
                    println!(";\n{}", l.count_sql);
                }
                if !l.params.is_empty() {
                    println!(
                        "-- parameters: {}",
                        l.params
                            .iter()
                            .map(|(n, v)| format!(":{n} = {v:?}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
            }
            Ok(true)
        }
        Cmd::Materialize { dir, dialect } => {
            let p = load(&dir)?;
            let d = dialect.unwrap_or(p.database);
            let s = proton_core::materialize::script(schema_of(&p)?, d);
            if s.is_empty() {
                println!("-- no model is marked @materialize");
            } else {
                println!("{s}");
            }
            Ok(true)
        }
        Cmd::Rls { dir, to } => {
            let p = load(&dir)?;
            let script = proton_core::rls::script_for(schema_of(&p)?, to.as_deref());
            println!("{}", script.map_err(anyhow::Error::msg)?);
            Ok(true)
        }
        Cmd::Advise { dir, json } => {
            let p = load(&dir)?;
            let advice = proton_core::advise::advise(schema_of(&p)?, p.database);
            let references = proton_core::advise::references(schema_of(&p)?, p.database);
            let covered = proton_core::advise::covered(schema_of(&p)?);
            let search = proton_core::advise::unindexed_names(schema_of(&p)?);
            let repeated = proton_core::advise::repeated(schema_of(&p)?);
            if json {
                let all = serde_json::json!({
                    "indexes": advice, "references": references, "covered": covered,
                    "search": search, "repeated": repeated
                });
                println!("{}", serde_json::to_string_pretty(&all)?);
                return Ok(true);
            }
            if advice.is_empty() {
                println!("the schema declares every index the rules use");
            } else {
                let (missing, has): (Vec<_>, Vec<_>) = advice.iter().partition(|a| a.has.is_none());
                for a in missing.iter().chain(&has) {
                    println!(
                        "@indexes(\"{}\") on {}: {}{}{}",
                        a.fields.join(", "),
                        a.model,
                        a.reason,
                        if a.declarable {
                            ""
                        } else {
                            " (a generated join model: declare it with @through to index it)"
                        },
                        match &a.has {
                            Some(ix) => format!(
                                "; it has an index on \"{}\", which may be enough",
                                ix.join(", ")
                            ),
                            None => String::new(),
                        }
                    );
                }
            }
            for a in &references {
                println!(
                    "@indexes(\"{}\") on {}, where there will be many: {}",
                    a.fields.join(", "),
                    a.model,
                    a.reason
                );
            }
            for c in &covered {
                println!(
                    "@indexes(\"{}\") on {} can go: the index on \"{}\" does the same, and \
                     each one makes writes slower",
                    c.fields.join(", "),
                    c.model,
                    c.by.join(", ")
                );
            }
            if !search.is_empty() {
                println!(
                    "`@search name: String` in {}, where there will be many: a search looks \
                     through their names, and without this index PostgreSQL reads every record",
                    search.join(", ")
                );
            }
            for r in &repeated {
                println!(
                    "\n{} permits of {} ask for the same: {}\n  {}",
                    r.permits.len(),
                    r.model,
                    r.condition,
                    r.permits.join("\n  ")
                );
                println!(
                    "one rule can say it, for them and for those to come:\n  {}\n\
                     add to its `unless` whoever keeps access without it, then take it out of \
                     the permits; `{CLI} diff` says whether anyone gained or lost access",
                    r.forbid
                );
            }
            Ok(true)
        }
        Cmd::Openapi { dir, server } => {
            let p = load(&dir)?;
            let schema = schema_of(&p)?;
            let matrix = ui::plan::matrix(schema);
            let rules = proton_core::screens::Rules::new(schema, &matrix);
            print!(
                "{}",
                ui::contract::for_server(schema, &rules, &p.operations, &p.jobs, &server)
            );
            Ok(true)
        }
        Cmd::Client { dir, check } => client(&dir, check),
        Cmd::Login { url, no_browser } => login(url, no_browser),
        Cmd::Logout => logout(),
        Cmd::Cloud { cmd } => cloud(cmd),
        Cmd::Agent { cmd } => agent(cmd),
        Cmd::Serve { dir, port } => {
            // A program of its own, built on what this one is made of.
            let name = format!("proton-server{}", std::env::consts::EXE_SUFFIX);
            let server = std::env::current_exe()?.with_file_name(name);
            let mut run = std::process::Command::new(&server);
            run.arg(dir).arg(port.to_string());
            // Become it, so that a signal to stop reaches the server itself,
            // and none is left behind.
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt as _;
                let e = run.exec();
                Err(e).with_context(|| format!("starting {}", server.display()))
            }
            #[cfg(not(unix))]
            {
                let ran = run
                    .status()
                    .with_context(|| format!("starting {}", server.display()))?;
                Ok(ran.success())
            }
        }
        Cmd::Mcp { dir } => {
            mcp::serve(dir)?;
            Ok(true)
        }
        Cmd::Ir { dir } => {
            let p = load(&dir)?;
            println!("{}", serde_json::to_string_pretty(schema_of(&p)?)?);
            Ok(true)
        }
        Cmd::Fuzz {
            dir,
            worlds,
            lists,
            seed,
            pg,
            pg_url,
            json,
        } => {
            let p = load(&dir)?;
            let schema = schema_of(&p)?;
            let target = (pg || pg_url.is_some()).then_some(pg_url.as_deref());
            let out = proton_engine::fuzz::run(schema, worlds, lists, seed, target)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                for m in out.mismatches.iter().take(10) {
                    println!(
                        "differs (seed {}): {} in tenant {:?}, {} on {}#{}: Cedar {}, evaluator {}, SQL {}{}\n  {}",
                        m.seed,
                        m.caller,
                        m.tenant,
                        m.action,
                        m.model,
                        m.id,
                        m.cedar.map_or("none".into(), |c| c.to_string()),
                        m.evaluator,
                        m.sql,
                        if m.out_of_tenant { ", outside the tenant of the request" } else { "" },
                        m.query
                    );
                    for e in &m.errors {
                        println!("  Cedar: {e}");
                    }
                }
                for d in out.list_mismatches.iter().take(10) {
                    println!(
                        "list differs (seed {}): {} in tenant {:?}, {} {}, {}: plain {}, candidates {}",
                        d.seed, d.caller, d.tenant, d.model, d.query, d.what, d.plain, d.candidates
                    );
                }
                println!(
                    "{} worlds, {} decisions ({} allowed), {} differ; {} lists ({} with rows; {} rewritten, {} with rows), {} differ",
                    out.worlds,
                    out.decisions,
                    out.allowed,
                    out.mismatches.len(),
                    out.lists,
                    out.lists_found,
                    out.lists_rewritten,
                    out.lists_rewritten_found,
                    out.list_mismatches.len()
                );
                for w in out.write_mismatches.iter().take(10) {
                    println!(
                        "write differs (seed {}): {} in tenant {:?}, {}: rules {}, SQL {}\n  {}",
                        w.seed, w.caller, w.tenant, w.what, w.rules, w.written, w.query
                    );
                }
                println!(
                    "{} writes ({} made; {} more refused beforehand), {} differ",
                    out.writes,
                    out.writes_made,
                    out.writes_refused,
                    out.write_mismatches.len()
                );
                if out.unjudged > 0 {
                    println!("{} decisions without Cedar, which takes no records in one another in a ring", out.unjudged);
                }
                if out.empty() {
                    println!("nothing was allowed or written, or no list had a row: agreeing on that says nothing; try more worlds or lists");
                }
            }
            Ok(out.passed() && !out.empty())
        }
        Cmd::Prove {
            dir,
            json,
            smt,
            verbose,
            keep,
        } => {
            let p = load(&dir)?;
            let schema = schema_of(&p)?;
            let v = Verifier::new(schema, &z3);
            let mut findings = proton_engine::checks::proofs(&v, &p.props);
            // Every example the solver gave, through the generated SQL too.
            sandbox::replay(schema, &mut findings)?;
            if let Some(check) = keep {
                return kept(&p, &findings, &check, json);
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&findings)?);
            } else {
                report::findings(&findings, verbose, smt);
            }
            let sql_agrees = findings.iter().all(|f| {
                f.counterexample
                    .as_ref()
                    .is_none_or(|c| c.sql_agrees != Some(false))
            });
            Ok(sql_agrees
                && findings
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
        Cmd::Diff {
            old,
            new,
            json,
            keep,
        } => {
            // Reading a project takes most of the time.
            let (po, pn) = std::thread::scope(|side| {
                let po = side.spawn(|| load(&old));
                let pn = load(&new);
                (po.join().expect("reading a project does not panic"), pn)
            });
            let (po, pn) = (po?, pn?);
            let so = schema_of(&po)?;
            let sn = schema_of(&pn)?;
            let findings = Verifier::new(sn, &z3).diff(so);
            if let Some(change) = keep {
                return kept(&pn, &findings, &change, json);
            }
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
            let d = dialect.unwrap_or(p.database);
            println!("{}", proton_core::sql::ddl(schema, d));
            if ddl {
                return Ok(true);
            }
            let roles = as_role.map(|r| schema.role_closure(&[r]));
            for m in schema.models.values().filter(|m| !m.access.is_empty()) {
                for a in proton_core::policy::Action::ALL {
                    let t = proton_core::policy::Target::Action(a);
                    println!("-- {} {}", m.name, a.as_str());
                    println!(
                        "{};
",
                        proton_core::sql::select(schema, &m.name, &t, roles.as_ref(), d)
                    );
                }
            }
            Ok(true)
        }
        Cmd::Migrate {
            dir,
            dialect,
            name,
            check,
            squash,
            draft,
            finish,
            discard,
            concurrent_indexes,
            force,
            database,
            json,
        } => {
            if let Some(url) = database {
                let r = waiting::report(&dir, &url)?;
                match json {
                    true => println!("{}", serde_json::to_string_pretty(&r)?),
                    false => report::waiting(&r),
                }
                return Ok(true);
            }
            let p = load(&dir)?;
            let schema = models_of(&p)?;
            let d = dialect.unwrap_or(p.database);
            if squash {
                match migrations::squash(&dir, schema, d, force)? {
                    Some(file) => println!("squashed into {file}; databases that applied the old files need to start fresh"),
                    None => println!("nothing to squash"),
                }
                return Ok(true);
            }
            if finish {
                let file = draft::finish(&dir, schema, d)?;
                println!("finished {file}: later changes go in the next migration");
                return Ok(true);
            }
            if discard {
                let file = draft::discard(&dir, schema, d, force)?;
                println!("discarded {file}; a database that applied it needs to start fresh");
                return Ok(true);
            }
            let m = migrations::load(&dir, schema, d)?;
            if check && json {
                println!("{}", serde_json::to_string_pretty(&m)?);
                return Ok(m.up_to_date());
            }
            for f in m.files.iter().filter(|f| f.edited) {
                println!("changed by hand: {}/{}", m.dir, f.name);
            }
            if let Some(f) = m.draft.as_ref().filter(|_| check) {
                println!("a draft: {}/{}; finish it before you deploy", m.dir, f.file);
            }
            if check {
                if m.up_to_date() {
                    println!("{}: up to date ({} files)", m.dir, m.files.len());
                } else {
                    println!("changes not in a migration yet:\n\n{}", m.render("pending"));
                }
                return Ok(m.up_to_date());
            }
            let dir_name = m.dir.clone();
            let written = match draft {
                true => m.draft(&dir, schema, &name)?.into_iter().collect(),
                false => m.write_files(&dir, schema, &name, concurrent_indexes)?,
            };
            if written.is_empty() {
                println!("{dir_name}: up to date");
            }
            for f in written {
                println!("wrote {f}");
            }
            Ok(true)
        }
        Cmd::New { dir, tenant } => {
            new::new(&dir, tenant.as_deref())?;
            let at = dir.display();
            if tenant.is_some() {
                println!(
                    "{at} has what every app needs. Its models come next: `{CLI} guide new-app`"
                );
            } else {
                println!("a team's notes, with rules, tests and sample data, in {at}\n");
                println!("  {CLI} run      start it, and sign in as Ana or Ben");
                println!("  claude          or another agent: say what you want instead");
                println!("  {CLI} serve    look at it in Atom Studio");
            }
            Ok(true)
        }
        Cmd::Guide { name } => {
            println!("{}", new::guide(&name)?.trim());
            Ok(true)
        }
        Cmd::Update { check, agents, yes } => update(check, agents, yes),
        Cmd::Completions { shell } => {
            let mut script = Vec::new();
            clap_complete::generate(shell, &mut Cli::command(), CLI, &mut script);
            print!("{}", String::from_utf8(script)?);
            Ok(true)
        }
        Cmd::Seeds { dir, sql } => {
            let p = load(&dir)?;
            let schema = schema_of(&p)?;
            let seeds::Checked { problems, records } = seeds::check(&dir, schema);
            for e in &problems {
                eprintln!("\x1b[31m✗ {e}\x1b[0m");
            }
            if !problems.is_empty() {
                return Ok(false);
            }
            match sql {
                None => {
                    println!("{} seed file(s), nothing wrong", seeds::list(&dir).len());
                    for (model, n) in records {
                        println!("  {n} {model}");
                    }
                    let untried = proton_engine::coverage::of(&dir, schema);
                    if !untried.is_empty() {
                        println!("\x1b[33mwhat they leave untried\x1b[0m");
                    }
                    for gap in untried {
                        println!("  {gap}");
                    }
                }
                Some(d) => {
                    for seed in seeds::sql(&dir, d)? {
                        println!("-- {}\n{}", seed.name, seed.parts.concat());
                    }
                }
            }
            Ok(true)
        }
        Cmd::Test {
            dir,
            sql,
            pg,
            pg_url,
            no_calls,
            verbose,
            json,
        } => {
            let p = load(&dir)?;
            let schema = schema_of(&p)?;
            let Some(suite) = &p.suite else {
                bail!("no access.tests.toml in {}", dir.display());
            };
            let results = proton_core::cases::run(schema, suite);
            let listed = proton_core::cases::run_lists(schema, suite);
            let lists_ok = listed.iter().all(|r| r.passed);
            let mut on = Vec::new();
            if sql {
                on.push(on_database::run(
                    &dir,
                    schema,
                    suite,
                    Dialect::Sqlite,
                    None,
                )?);
            }
            if pg || pg_url.is_some() {
                let url = pg_url.as_deref();
                on.push(on_database::run(
                    &dir,
                    schema,
                    suite,
                    Dialect::Postgres,
                    url,
                )?);
            }
            let calls = match no_calls {
                true => Default::default(),
                false => proton_engine::calls::run(&p),
            };
            let passed = lists_ok
                && results.iter().all(|r| r.passed)
                && on.iter().all(|d| d.passed)
                && calls.wrong().is_none();
            if json {
                let out = serde_json::json!({
                    "passed": passed,
                    "cases": results,
                    "lists": listed,
                    "databases": on,
                    "calls": calls,
                });
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                report::cases(&results, verbose);
                report::lists(&listed);
                on.iter().for_each(report::on_database);
                report::calls(&calls);
            }
            Ok(passed)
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
            let ask = explain::Ask {
                caller,
                tenant,
                model,
                id,
                action,
                field,
            };
            let explain::Explained {
                request: req,
                decision: d,
                cedar: c,
            } = explain::explain(schema, &suite, ask)?;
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

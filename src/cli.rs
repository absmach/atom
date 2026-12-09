//! Zero-dependency CLI parser for Atom runtime, migration, maintenance, and
//! AppSpec subcommands.

use std::{ffi::OsString, path::PathBuf};

use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Serve {
        grpc: bool,
    },
    Api {
        grpc: bool,
    },
    Worker {
        lock_wait_secs: u64,
    },
    Job {
        kind: JobKind,
        lock_wait_secs: u64,
        json: bool,
    },
    Migrate {
        lock_wait_secs: u64,
    },
    Bootstrap {
        file: Option<PathBuf>,
        lock_wait_secs: u64,
    },
    Appspec(AppspecCommand),
    Sqlite(SqliteCommand),
    Help(String),
    Version,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    AuditRetention,
    Purge,
    RefreshTokens,
    Events,
    Pki,
    BlobDeletions,
    SqliteCheckpoint,
}

impl JobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuditRetention => "audit-retention",
            Self::Purge => "purge",
            Self::RefreshTokens => "refresh-tokens",
            Self::Events => "events",
            Self::Pki => "pki",
            Self::BlobDeletions => "blob-deletions",
            Self::SqliteCheckpoint => "sqlite-checkpoint",
        }
    }

    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        match raw {
            "audit-retention" => Ok(Self::AuditRetention),
            "purge" => Ok(Self::Purge),
            "refresh-tokens" => Ok(Self::RefreshTokens),
            "events" => Ok(Self::Events),
            "pki" => Ok(Self::Pki),
            "blob-deletions" => Ok(Self::BlobDeletions),
            "sqlite-checkpoint" => Ok(Self::SqliteCheckpoint),
            other => anyhow::bail!(
                "unknown job kind '{other}'; expected one of: \
                 audit-retention, purge, refresh-tokens, events, pki, blob-deletions, sqlite-checkpoint"
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppspecCommand {
    Capabilities {
        json: bool,
    },
    Get {
        tenant_id: Option<Uuid>,
        app_id: Option<Uuid>,
        lock_wait_secs: u64,
        json: bool,
    },
    Plan {
        file: PathBuf,
        tenant_id: Option<Uuid>,
        expected_revision: Option<i64>,
        allow_destructive: bool,
        actor_id: Option<Uuid>,
        lock_wait_secs: u64,
        json: bool,
    },
    Apply {
        file: PathBuf,
        tenant_id: Option<Uuid>,
        expected_revision: Option<i64>,
        request_id: Option<Uuid>,
        allow_destructive: bool,
        actor_id: Option<Uuid>,
        lock_wait_secs: u64,
        json: bool,
    },
}

impl AppspecCommand {
    pub fn is_json(&self) -> bool {
        match self {
            Self::Capabilities { json }
            | Self::Get { json, .. }
            | Self::Plan { json, .. }
            | Self::Apply { json, .. } => *json,
        }
    }

    pub fn lock_wait_secs(&self) -> u64 {
        match self {
            Self::Capabilities { .. } => 0,
            Self::Get { lock_wait_secs, .. }
            | Self::Plan { lock_wait_secs, .. }
            | Self::Apply { lock_wait_secs, .. } => *lock_wait_secs,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqliteCommand {
    Checkpoint {
        lock_wait_secs: u64,
        json: bool,
    },
    Backup {
        out: PathBuf,
        blobs_dir: Option<PathBuf>,
        lock_wait_secs: u64,
        json: bool,
    },
    VerifyRestore {
        file: PathBuf,
        json: bool,
    },
}

impl SqliteCommand {
    pub fn is_json(&self) -> bool {
        match self {
            Self::Checkpoint { json, .. }
            | Self::Backup { json, .. }
            | Self::VerifyRestore { json, .. } => *json,
        }
    }
}

pub struct Cli;

impl Cli {
    pub fn parse() -> anyhow::Result<Command> {
        Self::parse_from(std::env::args_os())
    }

    pub fn parse_from<I, T>(args: I) -> anyhow::Result<Command>
    where
        I: IntoIterator<Item = T>,
        T: Into<OsString>,
    {
        let mut iter = args.into_iter().map(Into::into);
        // Skip argv[0].
        let _program = iter.next();
        let rest: Vec<OsString> = iter.collect();
        if rest.is_empty() {
            return Ok(Command::Serve { grpc: true });
        }

        let first = rest[0].to_string_lossy();
        match first.as_ref() {
            "--help" | "-h" => Ok(Command::Help(root_help())),
            "--version" | "-V" => Ok(Command::Version),
            "help" => parse_help(&rest[1..]),
            "serve" => parse_serve(&rest[1..], true),
            "api" => parse_serve(&rest[1..], false),
            "worker" => parse_worker(&rest[1..]),
            "job" => parse_job(&rest[1..]),
            "migrate" => parse_migrate(&rest[1..]),
            "bootstrap" => parse_bootstrap(&rest[1..]),
            "appspec" => parse_appspec(&rest[1..]),
            "sqlite" => parse_sqlite(&rest[1..]),
            other if other.starts_with('-') => {
                anyhow::bail!("unexpected flag '{other}'; run `atom --help` for usage")
            }
            other => {
                anyhow::bail!("unknown subcommand '{other}'; run `atom --help` for usage")
            }
        }
    }
}

fn parse_help(args: &[OsString]) -> anyhow::Result<Command> {
    if args.is_empty() {
        return Ok(Command::Help(root_help()));
    }
    if args.len() > 1 {
        anyhow::bail!("unexpected extra argument to `atom help`");
    }
    let topic = args[0].to_string_lossy();
    let text = match topic.as_ref() {
        "serve" | "api" => serve_help(topic.as_ref()),
        "worker" => worker_help(),
        "job" => job_help(),
        "migrate" => migrate_help(),
        "bootstrap" => bootstrap_help(),
        "appspec" => appspec_help(),
        "sqlite" => sqlite_help(),
        other => anyhow::bail!("unknown help topic '{other}'; run `atom --help`"),
    };
    Ok(Command::Help(text))
}

fn parse_serve(args: &[OsString], combined: bool) -> anyhow::Result<Command> {
    let cmd_name = if combined { "serve" } else { "api" };
    let mut grpc = true;
    for arg in args {
        let s = require_utf8(arg, cmd_name)?;
        match s {
            "--help" | "-h" => return Ok(Command::Help(serve_help(cmd_name))),
            "--no-grpc" => grpc = false,
            other => anyhow::bail!("unexpected argument '{other}' for `atom {cmd_name}`"),
        }
    }
    if combined {
        Ok(Command::Serve { grpc })
    } else {
        Ok(Command::Api { grpc })
    }
}

fn parse_worker(args: &[OsString]) -> anyhow::Result<Command> {
    let mut lock_wait_secs = 0_u64;
    let mut idx = 0;
    while idx < args.len() {
        let s = require_utf8(&args[idx], "worker")?;
        if s == "--help" || s == "-h" {
            return Ok(Command::Help(worker_help()));
        }
        if let Some(val) = take_opt_value(args, &mut idx, "--lock-wait-secs")? {
            lock_wait_secs = parse_u64_os(&val, "--lock-wait-secs")?;
            continue;
        }
        anyhow::bail!("unexpected argument '{s}' for `atom worker`");
    }
    Ok(Command::Worker { lock_wait_secs })
}

fn parse_job(args: &[OsString]) -> anyhow::Result<Command> {
    if args.is_empty() {
        anyhow::bail!("`atom job` requires a job kind; run `atom job --help`");
    }
    let mut kind: Option<JobKind> = None;
    let mut lock_wait_secs = 0_u64;
    let mut json = false;
    let mut idx = 0;
    while idx < args.len() {
        let s = require_utf8(&args[idx], "job")?;
        if s == "--help" || s == "-h" {
            return Ok(Command::Help(job_help()));
        }
        if s == "--json" {
            json = true;
            idx += 1;
            continue;
        }
        if let Some(val) = take_opt_value(args, &mut idx, "--lock-wait-secs")? {
            lock_wait_secs = parse_u64_os(&val, "--lock-wait-secs")?;
            continue;
        }
        if s.starts_with('-') {
            anyhow::bail!("unexpected flag '{s}' for `atom job`");
        }
        if kind.is_some() {
            anyhow::bail!("unexpected positional argument '{s}' for `atom job`");
        }
        kind = Some(JobKind::parse(s)?);
        idx += 1;
    }
    let kind = kind.ok_or_else(|| anyhow::anyhow!("`atom job` requires a job kind"))?;
    Ok(Command::Job {
        kind,
        lock_wait_secs,
        json,
    })
}

fn parse_migrate(args: &[OsString]) -> anyhow::Result<Command> {
    let mut lock_wait_secs = 0_u64;
    let mut idx = 0;
    while idx < args.len() {
        let s = require_utf8(&args[idx], "migrate")?;
        if s == "--help" || s == "-h" {
            return Ok(Command::Help(migrate_help()));
        }
        if let Some(val) = take_opt_value(args, &mut idx, "--lock-wait-secs")? {
            lock_wait_secs = parse_u64_os(&val, "--lock-wait-secs")?;
            continue;
        }
        anyhow::bail!("unexpected argument '{s}' for `atom migrate`");
    }
    Ok(Command::Migrate { lock_wait_secs })
}

fn parse_bootstrap(args: &[OsString]) -> anyhow::Result<Command> {
    let mut file: Option<PathBuf> = None;
    let mut lock_wait_secs = 0_u64;
    let mut idx = 0;
    while idx < args.len() {
        let s = require_utf8(&args[idx], "bootstrap")?;
        if s == "--help" || s == "-h" {
            return Ok(Command::Help(bootstrap_help()));
        }
        if let Some(val) = take_opt_value(args, &mut idx, "--file")? {
            file = Some(PathBuf::from(val));
            continue;
        }
        if let Some(val) = take_opt_value(args, &mut idx, "--lock-wait-secs")? {
            lock_wait_secs = parse_u64_os(&val, "--lock-wait-secs")?;
            continue;
        }
        anyhow::bail!("unexpected argument '{s}' for `atom bootstrap`");
    }
    Ok(Command::Bootstrap {
        file,
        lock_wait_secs,
    })
}

fn parse_appspec(args: &[OsString]) -> anyhow::Result<Command> {
    if args.is_empty() {
        anyhow::bail!("`atom appspec` requires a subcommand; run `atom appspec --help`");
    }
    let sub = require_utf8(&args[0], "appspec")?;
    if sub == "--help" || sub == "-h" {
        return Ok(Command::Help(appspec_help()));
    }
    let rest = &args[1..];
    match sub {
        "capabilities" => {
            let mut json = false;
            for arg in rest {
                let s = require_utf8(arg, "appspec capabilities")?;
                match s {
                    "--help" | "-h" => return Ok(Command::Help(appspec_help())),
                    "--json" => json = true,
                    other => anyhow::bail!(
                        "unexpected argument '{other}' for `atom appspec capabilities`"
                    ),
                }
            }
            Ok(Command::Appspec(AppspecCommand::Capabilities { json }))
        }
        "get" => {
            let mut tenant_id = None;
            let mut app_id = None;
            let mut lock_wait_secs = 0_u64;
            let mut json = false;
            let mut idx = 0;
            while idx < rest.len() {
                let s = require_utf8(&rest[idx], "appspec get")?;
                if s == "--help" || s == "-h" {
                    return Ok(Command::Help(appspec_help()));
                }
                if s == "--json" {
                    json = true;
                    idx += 1;
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--tenant-id")? {
                    tenant_id = Some(parse_uuid_os(&val, "--tenant-id")?);
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--app-id")? {
                    app_id = Some(parse_uuid_os(&val, "--app-id")?);
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--lock-wait-secs")? {
                    lock_wait_secs = parse_u64_os(&val, "--lock-wait-secs")?;
                    continue;
                }
                anyhow::bail!("unexpected argument '{s}' for `atom appspec get`");
            }
            Ok(Command::Appspec(AppspecCommand::Get {
                tenant_id,
                app_id,
                lock_wait_secs,
                json,
            }))
        }
        "plan" => {
            let mut file: Option<PathBuf> = None;
            let mut tenant_id = None;
            let mut expected_revision = None;
            let mut allow_destructive = false;
            let mut actor_id = None;
            let mut lock_wait_secs = 0_u64;
            let mut json = false;
            let mut idx = 0;
            while idx < rest.len() {
                let s = require_utf8(&rest[idx], "appspec plan")?;
                if s == "--help" || s == "-h" {
                    return Ok(Command::Help(appspec_help()));
                }
                if s == "--allow-destructive" {
                    allow_destructive = true;
                    idx += 1;
                    continue;
                }
                if s == "--json" {
                    json = true;
                    idx += 1;
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--file")? {
                    file = Some(PathBuf::from(val));
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--tenant-id")? {
                    tenant_id = Some(parse_uuid_os(&val, "--tenant-id")?);
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--expected-revision")? {
                    expected_revision = Some(parse_i64_os(&val, "--expected-revision")?);
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--actor-id")? {
                    actor_id = Some(parse_uuid_os(&val, "--actor-id")?);
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--lock-wait-secs")? {
                    lock_wait_secs = parse_u64_os(&val, "--lock-wait-secs")?;
                    continue;
                }
                anyhow::bail!("unexpected argument '{s}' for `atom appspec plan`");
            }
            let file =
                file.ok_or_else(|| anyhow::anyhow!("`atom appspec plan` requires --file <path>"))?;
            Ok(Command::Appspec(AppspecCommand::Plan {
                file,
                tenant_id,
                expected_revision,
                allow_destructive,
                actor_id,
                lock_wait_secs,
                json,
            }))
        }
        "apply" => {
            let mut file: Option<PathBuf> = None;
            let mut tenant_id = None;
            let mut expected_revision = None;
            let mut request_id = None;
            let mut allow_destructive = false;
            let mut actor_id = None;
            let mut lock_wait_secs = 0_u64;
            let mut json = false;
            let mut idx = 0;
            while idx < rest.len() {
                let s = require_utf8(&rest[idx], "appspec apply")?;
                if s == "--help" || s == "-h" {
                    return Ok(Command::Help(appspec_help()));
                }
                if s == "--allow-destructive" {
                    allow_destructive = true;
                    idx += 1;
                    continue;
                }
                if s == "--json" {
                    json = true;
                    idx += 1;
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--file")? {
                    file = Some(PathBuf::from(val));
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--tenant-id")? {
                    tenant_id = Some(parse_uuid_os(&val, "--tenant-id")?);
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--expected-revision")? {
                    expected_revision = Some(parse_i64_os(&val, "--expected-revision")?);
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--request-id")? {
                    request_id = Some(parse_uuid_os(&val, "--request-id")?);
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--actor-id")? {
                    actor_id = Some(parse_uuid_os(&val, "--actor-id")?);
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--lock-wait-secs")? {
                    lock_wait_secs = parse_u64_os(&val, "--lock-wait-secs")?;
                    continue;
                }
                anyhow::bail!("unexpected argument '{s}' for `atom appspec apply`");
            }
            let file = file
                .ok_or_else(|| anyhow::anyhow!("`atom appspec apply` requires --file <path>"))?;
            Ok(Command::Appspec(AppspecCommand::Apply {
                file,
                tenant_id,
                expected_revision,
                request_id,
                allow_destructive,
                actor_id,
                lock_wait_secs,
                json,
            }))
        }
        other => anyhow::bail!(
            "unknown `atom appspec` subcommand '{other}'; expected capabilities, get, plan, or apply"
        ),
    }
}

fn parse_sqlite(args: &[OsString]) -> anyhow::Result<Command> {
    if args.is_empty() {
        anyhow::bail!("`atom sqlite` requires a subcommand; run `atom sqlite --help`");
    }
    let sub = require_utf8(&args[0], "sqlite")?;
    if sub == "--help" || sub == "-h" {
        return Ok(Command::Help(sqlite_help()));
    }
    let rest = &args[1..];
    match sub {
        "checkpoint" => {
            let mut lock_wait_secs = 0_u64;
            let mut json = false;
            let mut idx = 0;
            while idx < rest.len() {
                let s = require_utf8(&rest[idx], "sqlite checkpoint")?;
                if s == "--help" || s == "-h" {
                    return Ok(Command::Help(sqlite_help()));
                }
                if s == "--json" {
                    json = true;
                    idx += 1;
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--lock-wait-secs")? {
                    lock_wait_secs = parse_u64_os(&val, "--lock-wait-secs")?;
                    continue;
                }
                anyhow::bail!("unexpected argument '{s}' for `atom sqlite checkpoint`");
            }
            Ok(Command::Sqlite(SqliteCommand::Checkpoint {
                lock_wait_secs,
                json,
            }))
        }
        "backup" => {
            let mut out: Option<PathBuf> = None;
            let mut blobs_dir: Option<PathBuf> = None;
            let mut lock_wait_secs = 0_u64;
            let mut json = false;
            let mut idx = 0;
            while idx < rest.len() {
                let s = require_utf8(&rest[idx], "sqlite backup")?;
                if s == "--help" || s == "-h" {
                    return Ok(Command::Help(sqlite_help()));
                }
                if s == "--json" {
                    json = true;
                    idx += 1;
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--out")? {
                    out = Some(PathBuf::from(val));
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--blobs-dir")? {
                    blobs_dir = Some(PathBuf::from(val));
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--lock-wait-secs")? {
                    lock_wait_secs = parse_u64_os(&val, "--lock-wait-secs")?;
                    continue;
                }
                anyhow::bail!("unexpected argument '{s}' for `atom sqlite backup`");
            }
            let out =
                out.ok_or_else(|| anyhow::anyhow!("`atom sqlite backup` requires --out <path>"))?;
            Ok(Command::Sqlite(SqliteCommand::Backup {
                out,
                blobs_dir,
                lock_wait_secs,
                json,
            }))
        }
        "verify-restore" => {
            let mut file: Option<PathBuf> = None;
            let mut json = false;
            let mut idx = 0;
            while idx < rest.len() {
                let s = require_utf8(&rest[idx], "sqlite verify-restore")?;
                if s == "--help" || s == "-h" {
                    return Ok(Command::Help(sqlite_help()));
                }
                if s == "--json" {
                    json = true;
                    idx += 1;
                    continue;
                }
                if let Some(val) = take_opt_value(rest, &mut idx, "--file")? {
                    file = Some(PathBuf::from(val));
                    continue;
                }
                anyhow::bail!("unexpected argument '{s}' for `atom sqlite verify-restore`");
            }
            let file = file.ok_or_else(|| {
                anyhow::anyhow!("`atom sqlite verify-restore` requires --file <path>")
            })?;
            Ok(Command::Sqlite(SqliteCommand::VerifyRestore { file, json }))
        }
        other => anyhow::bail!(
            "unknown `atom sqlite` subcommand '{other}'; expected checkpoint, backup, or verify-restore"
        ),
    }
}

fn require_utf8<'a>(os: &'a OsString, ctx: &str) -> anyhow::Result<&'a str> {
    os.to_str()
        .ok_or_else(|| anyhow::anyhow!("non-UTF-8 argument in `atom {ctx}`"))
}

fn take_opt_value(
    args: &[OsString],
    idx: &mut usize,
    flag: &str,
) -> anyhow::Result<Option<OsString>> {
    let Some(current) = args.get(*idx) else {
        return Ok(None);
    };
    let Some(s) = current.to_str() else {
        return Ok(None);
    };
    if s == flag {
        let Some(next) = args.get(*idx + 1) else {
            anyhow::bail!("flag {flag} requires a value");
        };
        if next.to_str().is_some_and(|v| v.starts_with('-')) {
            anyhow::bail!("flag {flag} requires a value");
        }
        *idx += 2;
        return Ok(Some(next.clone()));
    }
    if let Some(prefix) = s.strip_prefix(flag).and_then(|rest| rest.strip_prefix('=')) {
        if prefix.is_empty() {
            anyhow::bail!("flag {flag} requires a non-empty value");
        }
        *idx += 1;
        return Ok(Some(OsString::from(prefix)));
    }
    Ok(None)
}

fn parse_u64_os(val: &OsString, flag: &str) -> anyhow::Result<u64> {
    let s = val
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("{flag} must be valid UTF-8"))?;
    s.parse::<u64>()
        .map_err(|e| anyhow::anyhow!("invalid integer for {flag} ('{s}'): {e}"))
}

fn parse_i64_os(val: &OsString, flag: &str) -> anyhow::Result<i64> {
    let s = val
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("{flag} must be valid UTF-8"))?;
    s.parse::<i64>()
        .map_err(|e| anyhow::anyhow!("invalid integer for {flag} ('{s}'): {e}"))
}

fn parse_uuid_os(val: &OsString, flag: &str) -> anyhow::Result<Uuid> {
    let s = val
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("{flag} must be valid UTF-8"))?;
    s.parse::<Uuid>()
        .map_err(|e| anyhow::anyhow!("invalid UUID for {flag} ('{s}'): {e}"))
}

fn root_help() -> String {
    "\
Atom — Identity & Authorization Service

USAGE:
  atom [COMMAND]

COMMANDS:
  serve       Run HTTP, gRPC, and background maintenance workers (default)
  api         Run HTTP (and optional gRPC) listeners without background workers
  worker      Run background maintenance workers without HTTP/gRPC listeners
  job         Run a single bounded maintenance pass and exit
  migrate     Apply database migrations and exit
  bootstrap   Apply migrations, PKI, admin/service, and YAML bootstrap and exit
  appspec     Inspect, plan, or apply declarative AppSpec v1 definitions
  sqlite      SQLite WAL checkpoint, backup, and isolated restore verification
  help        Show help for a subcommand

OPTIONS:
  -h, --help      Print help information
  -V, --version   Print version information"
        .to_string()
}

fn serve_help(cmd: &str) -> String {
    format!(
        "\
USAGE:
  atom {cmd} [--no-grpc]

OPTIONS:
  --no-grpc   Disable the gRPC listener (readiness reports grpc_ready=disabled)
  -h, --help  Print help information"
    )
}

fn worker_help() -> String {
    "\
USAGE:
  atom worker [--lock-wait-secs <N>]

OPTIONS:
  --lock-wait-secs <N>  Seconds to wait for SQLite single-owner lock (default: 0)
  -h, --help            Print help information"
        .to_string()
}

fn job_help() -> String {
    "\
USAGE:
  atom job <KIND> [--lock-wait-secs <N>] [--json]

KINDS:
  audit-retention
  purge
  refresh-tokens
  events
  pki
  blob-deletions
  sqlite-checkpoint

OPTIONS:
  --lock-wait-secs <N>  Seconds to wait for SQLite single-owner lock (default: 0)
  --json                Emit machine-readable JSON output
  -h, --help            Print help information"
        .to_string()
}

fn migrate_help() -> String {
    "\
USAGE:
  atom migrate [--lock-wait-secs <N>]

OPTIONS:
  --lock-wait-secs <N>  Seconds to wait for SQLite single-owner lock (default: 0)
  -h, --help            Print help information"
        .to_string()
}

fn bootstrap_help() -> String {
    "\
USAGE:
  atom bootstrap [--file <PATH>] [--lock-wait-secs <N>]

OPTIONS:
  --file <PATH>         Override ATOM_BOOTSTRAP_FILE path
  --lock-wait-secs <N>  Seconds to wait for SQLite single-owner lock (default: 0)
  -h, --help            Print help information"
        .to_string()
}

fn appspec_help() -> String {
    "\
USAGE:
  atom appspec <SUBCOMMAND>

SUBCOMMANDS:
  capabilities [--json]
  get [--tenant-id <UUID>] [--app-id <UUID>] [--lock-wait-secs <N>] [--json]
  plan --file <PATH> [--tenant-id <UUID>] [--expected-revision <N>] [--allow-destructive] [--actor-id <UUID>] [--lock-wait-secs <N>] [--json]
  apply --file <PATH> [--tenant-id <UUID>] [--expected-revision <N>] [--request-id <UUID>] [--allow-destructive] [--actor-id <UUID>] [--lock-wait-secs <N>] [--json]"
        .to_string()
}

fn sqlite_help() -> String {
    "\
USAGE:
  atom sqlite <SUBCOMMAND>

SUBCOMMANDS:
  checkpoint [--lock-wait-secs <N>] [--json]
  backup --out <PATH> [--blobs-dir <DIR>] [--lock-wait-secs <N>] [--json]
  verify-restore --file <PATH> [--json]"
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> anyhow::Result<Command> {
        let mut all = vec!["atom"];
        all.extend_from_slice(args);
        Cli::parse_from(all)
    }

    #[test]
    fn defaults_to_serve_with_grpc() {
        assert_eq!(parse(&[]).unwrap(), Command::Serve { grpc: true });
        assert_eq!(parse(&["serve"]).unwrap(), Command::Serve { grpc: true });
        assert_eq!(
            parse(&["serve", "--no-grpc"]).unwrap(),
            Command::Serve { grpc: false }
        );
    }

    #[test]
    fn parses_api_and_worker_modes() {
        assert_eq!(parse(&["api"]).unwrap(), Command::Api { grpc: true });
        assert_eq!(
            parse(&["api", "--no-grpc"]).unwrap(),
            Command::Api { grpc: false }
        );
        assert_eq!(
            parse(&["worker"]).unwrap(),
            Command::Worker { lock_wait_secs: 0 }
        );
        assert_eq!(
            parse(&["worker", "--lock-wait-secs", "15"]).unwrap(),
            Command::Worker { lock_wait_secs: 15 }
        );
    }

    #[test]
    fn parses_all_job_kinds_and_flags() {
        for (raw, kind) in [
            ("audit-retention", JobKind::AuditRetention),
            ("purge", JobKind::Purge),
            ("refresh-tokens", JobKind::RefreshTokens),
            ("events", JobKind::Events),
            ("pki", JobKind::Pki),
            ("blob-deletions", JobKind::BlobDeletions),
            ("sqlite-checkpoint", JobKind::SqliteCheckpoint),
        ] {
            assert_eq!(
                parse(&["job", raw, "--lock-wait-secs=5", "--json"]).unwrap(),
                Command::Job {
                    kind,
                    lock_wait_secs: 5,
                    json: true,
                }
            );
        }
    }

    #[test]
    fn parses_migrate_and_bootstrap() {
        assert_eq!(
            parse(&["migrate", "--lock-wait-secs", "10"]).unwrap(),
            Command::Migrate { lock_wait_secs: 10 }
        );
        assert_eq!(
            parse(&[
                "bootstrap",
                "--file",
                "/etc/atom/boot.yaml",
                "--lock-wait-secs=3"
            ])
            .unwrap(),
            Command::Bootstrap {
                file: Some(PathBuf::from("/etc/atom/boot.yaml")),
                lock_wait_secs: 3,
            }
        );
    }

    #[test]
    fn parses_appspec_subcommands() {
        let tenant = Uuid::new_v4();
        let req = Uuid::new_v4();
        let actor = Uuid::new_v4();
        assert_eq!(
            parse(&["appspec", "capabilities", "--json"]).unwrap(),
            Command::Appspec(AppspecCommand::Capabilities { json: true })
        );
        assert_eq!(
            parse(&[
                "appspec",
                "get",
                "--tenant-id",
                &tenant.to_string(),
                "--lock-wait-secs",
                "4",
                "--json"
            ])
            .unwrap(),
            Command::Appspec(AppspecCommand::Get {
                tenant_id: Some(tenant),
                app_id: None,
                lock_wait_secs: 4,
                json: true,
            })
        );
        assert_eq!(
            parse(&[
                "appspec",
                "plan",
                "--file",
                "spec.yaml",
                "--expected-revision",
                "2",
                "--allow-destructive",
                "--json",
            ])
            .unwrap(),
            Command::Appspec(AppspecCommand::Plan {
                file: PathBuf::from("spec.yaml"),
                tenant_id: None,
                expected_revision: Some(2),
                allow_destructive: true,
                actor_id: None,
                lock_wait_secs: 0,
                json: true,
            })
        );
        assert_eq!(
            parse(&[
                "appspec",
                "apply",
                "--file=spec.json",
                "--tenant-id",
                &tenant.to_string(),
                "--expected-revision=7",
                "--request-id",
                &req.to_string(),
                "--actor-id",
                &actor.to_string(),
            ])
            .unwrap(),
            Command::Appspec(AppspecCommand::Apply {
                file: PathBuf::from("spec.json"),
                tenant_id: Some(tenant),
                expected_revision: Some(7),
                request_id: Some(req),
                allow_destructive: false,
                actor_id: Some(actor),
                lock_wait_secs: 0,
                json: false,
            })
        );
    }

    #[test]
    fn parses_sqlite_subcommands() {
        assert_eq!(
            parse(&["sqlite", "checkpoint", "--lock-wait-secs", "12", "--json"]).unwrap(),
            Command::Sqlite(SqliteCommand::Checkpoint {
                lock_wait_secs: 12,
                json: true,
            })
        );
        assert_eq!(
            parse(&[
                "sqlite",
                "backup",
                "--out",
                "/backups/snap.db",
                "--blobs-dir",
                "/var/lib/atom/blobs",
                "--json",
            ])
            .unwrap(),
            Command::Sqlite(SqliteCommand::Backup {
                out: PathBuf::from("/backups/snap.db"),
                blobs_dir: Some(PathBuf::from("/var/lib/atom/blobs")),
                lock_wait_secs: 0,
                json: true,
            })
        );
        assert_eq!(
            parse(&[
                "sqlite",
                "verify-restore",
                "--file",
                "/backups/snap.db",
                "--json"
            ])
            .unwrap(),
            Command::Sqlite(SqliteCommand::VerifyRestore {
                file: PathBuf::from("/backups/snap.db"),
                json: true,
            })
        );
    }

    #[test]
    fn parses_help_and_version() {
        assert!(matches!(parse(&["--help"]).unwrap(), Command::Help(_)));
        assert!(matches!(parse(&["-h"]).unwrap(), Command::Help(_)));
        assert!(matches!(parse(&["help"]).unwrap(), Command::Help(_)));
        assert!(matches!(
            parse(&["help", "sqlite"]).unwrap(),
            Command::Help(_)
        ));
        assert!(matches!(
            parse(&["sqlite", "--help"]).unwrap(),
            Command::Help(_)
        ));
        assert_eq!(parse(&["--version"]).unwrap(), Command::Version);
        assert_eq!(parse(&["-V"]).unwrap(), Command::Version);
    }

    #[test]
    fn rejects_invalid_commands_and_missing_required_flags() {
        assert!(parse(&["--bogus"]).is_err());
        assert!(parse(&["bogus"]).is_err());
        assert!(parse(&["serve", "--unknown"]).is_err());
        assert!(parse(&["job"]).is_err());
        assert!(parse(&["job", "unknown"]).is_err());
        assert!(parse(&["worker", "--lock-wait-secs", "abc"]).is_err());
        assert!(parse(&["worker", "--lock-wait-secs"]).is_err());
        assert!(parse(&["appspec", "plan"]).is_err());
        assert!(parse(&["appspec", "apply"]).is_err());
        assert!(parse(&["sqlite", "backup"]).is_err());
        assert!(parse(&["sqlite", "verify-restore"]).is_err());
        assert!(parse(&["appspec", "get", "--tenant-id", "not-a-uuid"]).is_err());
    }
}

//! A project's code in git, and in Atom Cloud's repository of its app. Plain
//! git: the person and their agents may use it beside this.

use super::login;
use crate::stack;
use anyhow::{bail, ensure, Context as _, Result};
use serde::Serialize;
use std::io::{BufRead, Write as _};
use std::path::Path;
use std::process::{Command, Output, Stdio};

/// The branch that a new project begins on, and that a release is made of.
const MAIN: &str = "main";
/// The most changed files that are named.
const MOST: usize = 300;

#[derive(Debug, Default, Serialize)]
pub struct State {
    /// The cloud, when somebody is signed in, and what they are called there.
    pub cloud: Option<String>,
    pub name: String,
    /// The project is a git repository of its own.
    pub repository: bool,
    /// It is a folder of this larger one, which the cloud cannot take.
    pub within: Option<String>,
    /// None while no branch is checked out.
    pub branch: Option<String>,
    pub remote: Option<Remote>,
    /// Files that changed since the last commit, and how many there are.
    pub changes: Vec<Change>,
    pub changed: usize,
    pub last: Option<Commit>,
    /// Commits that the cloud's branch does not have, and the other way round,
    /// as of the last push or fetch.
    pub ahead: usize,
    pub behind: usize,
}

/// The app's repository in the cloud.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Remote {
    /// Git's name for it here.
    pub name: String,
    pub cloud: String,
    pub workspace: String,
    pub app: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub path: String,
    pub how: How,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    New,
    Changed,
    Gone,
    /// Both sides of a merge changed it, and nobody said yet which holds.
    Conflict,
}

#[derive(Debug, Serialize)]
pub struct Commit {
    pub id: String,
    pub message: String,
}

fn git(dir: &Path) -> Command {
    let mut git = stack::within(dir, Command::new("git"));
    // Its words are read here, and nobody is there to answer a question.
    git.envs([("LC_ALL", "C.UTF-8"), ("GIT_TERMINAL_PROMPT", "0")]);
    git
}

fn run(mut git: Command, input: &str) -> Result<Output> {
    let mut child = git
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting git: is it installed?")?;
    let _ = (child.stdin.take().context("no input")?).write_all(input.as_bytes());
    Ok(child.wait_with_output()?)
}

/// What git says to `args`, without the last line's end.
fn say(dir: &Path, args: &[&str]) -> Result<String> {
    let mut git = git(dir);
    git.args(args);
    let out = run(git, "")?;
    ensure!(out.status.success(), "git {}: {}", args[0], words(&out));
    Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

fn words(out: &Output) -> String {
    let said = [&out.stderr, &out.stdout].map(|b| String::from_utf8_lossy(b).trim().to_string());
    said.into_iter().find(|s| !s.is_empty()).unwrap_or_default()
}

/// The folder of the repository that `dir` is in.
fn top(dir: &Path) -> Option<std::path::PathBuf> {
    let top = say(dir, &["rev-parse", "--show-toplevel"]).ok()?;
    Path::new(&top).canonicalize().ok()
}

pub fn state(dir: &Path) -> Result<State> {
    let dir = &dir.canonicalize()?;
    let mut state = State::default();
    if let Some(kept) = login::kept() {
        (state.cloud, state.name) = (Some(kept.url), kept.name);
    }
    match top(dir) {
        Some(top) if top == *dir => state.repository = true,
        Some(top) => state.within = Some(top.display().to_string()),
        None => {}
    }
    if !state.repository {
        return Ok(state);
    }
    state.branch = say(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok();
    state.remote = remote(dir)?;
    state.changes = changes(dir)?;
    state.changed = state.changes.len();
    state.changes.truncate(MOST);
    state.last = last(dir);
    if state.last.is_some() {
        (state.ahead, state.behind) = apart(dir, &state)?;
    }
    Ok(state)
}

fn last(dir: &Path) -> Option<Commit> {
    let said = say(dir, &["log", "-1", "--format=%H%n%s"]).ok()?;
    let (id, message) = said.split_once('\n').unwrap_or((&said, ""));
    Some(Commit {
        id: id.into(),
        message: message.into(),
    })
}

fn apart(dir: &Path, state: &State) -> Result<(usize, usize)> {
    let there = match (&state.remote, &state.branch) {
        (Some(r), Some(b)) => format!("refs/remotes/{}/{b}", r.name),
        _ => return Ok((0, 0)),
    };
    let count =
        |of: &str| -> Result<usize> { Ok(say(dir, &["rev-list", "--count", of, "--"])?.parse()?) };
    if say(dir, &["rev-parse", "--verify", "--quiet", &there]).is_err() {
        return Ok((count("HEAD")?, 0));
    }
    Ok((
        count(&format!("{there}..HEAD"))?,
        count(&format!("HEAD..{there}"))?,
    ))
}

fn changes(dir: &Path) -> Result<Vec<Change>> {
    let args = [
        "status",
        "--porcelain",
        "-z",
        "--untracked-files=all",
        "--no-renames",
    ];
    Ok(read_changes(&say(dir, &args)?))
}

/// `XY path`, each ended by a zero.
fn read_changes(said: &str) -> Vec<Change> {
    let change = |line: &str| {
        let (marks, path) = (line.get(..2)?, line.get(3..)?);
        let how = match marks {
            "??" => How::New,
            m if m.contains('U') || m == "AA" || m == "DD" => How::Conflict,
            m if m.contains('D') => How::Gone,
            m if m.contains('A') => How::New,
            _ => How::Changed,
        };
        Some(Change {
            path: path.into(),
            how,
        })
    };
    said.split('\0').filter_map(change).collect()
}

/// The remote that is an app's repository in a cloud.
fn remote(dir: &Path) -> Result<Option<Remote>> {
    let all = say(dir, &["remote"])?;
    let mut found = None;
    for name in all.lines() {
        // As it is written, whatever git makes of it on this machine.
        let Ok(url) = say(dir, &["config", "--get", &format!("remote.{name}.url")]) else {
            continue;
        };
        if let Some(remote) = read_remote(name, &url) {
            // The one that can be pushed to, of several.
            if found.is_none() || login::kept().is_some_and(|k| k.url == remote.cloud) {
                found = Some(remote);
            }
        }
    }
    Ok(found)
}

fn read_remote(name: &str, url: &str) -> Option<Remote> {
    let (cloud, path) = url.rsplit_once("/git/")?;
    let (workspace, app) = path.strip_suffix(".git")?.split_once('/')?;
    super::http::safe(cloud).ok()?;
    (!workspace.is_empty() && !app.is_empty() && !app.contains('/')).then(|| Remote {
        name: name.into(),
        cloud: cloud.into(),
        workspace: workspace.into(),
        app: app.into(),
    })
}

/// Keep the project's code in the repository of `app`, which is added to the
/// workspace first when it gets a `name`. Makes the project a git repository
/// if it is none, and has git ask `atom` for the token.
pub fn connect(dir: &Path, workspace: &str, app: &str, name: Option<&str>) -> Result<State> {
    let dir = &dir.canonicalize()?;
    let is = state(dir)?;
    if let Some(top) = is.within {
        bail!(
            "this project is a folder of the git repository {top}, and the cloud takes a \
             project that is one of its own: move it out, or run `git init` in it first"
        );
    }
    let (cloud, _) = login::token()?;
    match name {
        Some(name) => super::add_app(workspace, app, name)?,
        None => {
            let all = super::workspaces()?;
            let there = all.iter().find(|w| w.name == workspace);
            ensure!(
                there.is_some_and(|w| w.apps.iter().any(|a| a.slug == app)),
                "there is no app {workspace}/{app} that you may see"
            );
        }
    }
    if !is.repository {
        say(dir, &["init", "--quiet", "--initial-branch", MAIN])?;
    }
    let url = format!("{cloud}/git/{workspace}/{app}.git");
    let names = say(dir, &["remote"])?;
    match is.remote {
        Some(old) => say(dir, &["remote", "set-url", &old.name, &url])?,
        None => {
            let free = |n: &&str| !names.lines().any(|l| l == *n);
            let name = ["origin", "cloud", "atom-cloud"].into_iter().find(free);
            let name = name.context("no name is free for the remote")?;
            say(dir, &["remote", "add", name, &url])?
        }
    };
    // For git by itself. The empty one first: no other helper keeps the token.
    let helper = format!("credential.{cloud}.helper");
    say(dir, &["config", "--local", "--replace-all", &helper, ""])?;
    let ours = format!("!{} cloud credential", crate::CLI);
    say(dir, &["config", "--local", "--add", &helper, &ours])?;
    state(dir)
}

/// Whether a file's name says that it holds a secret.
fn secret(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    let example = [".example", ".sample", ".template"];
    (name == ".env" || name.starts_with(".env.")) && !example.iter().any(|e| name.ends_with(e))
        || [".pem", ".key", ".p12", ".pfx"]
            .iter()
            .any(|e| name.ends_with(e))
        || matches!(
            name,
            "id_rsa" | "id_ed25519" | "id_ecdsa" | ".netrc" | "credentials.json"
        )
}

/// Commit `files`, or every change there is.
pub fn commit(dir: &Path, message: &str, files: &[String]) -> Result<Commit> {
    let dir = &dir.canonicalize()?;
    ensure!(!message.trim().is_empty(), "the commit needs a message");
    let is = state(dir)?;
    ensure!(
        is.repository,
        "this project is no git repository of its own yet: connect it to Atom Cloud, or run \
         `git init`"
    );
    ensure!(
        is.branch.is_some(),
        "no branch is checked out: `git switch` to one first"
    );
    let paths: Vec<&str> = match files {
        [] => vec!["."],
        some => some.iter().map(String::as_str).collect(),
    };
    let within = |path: &str| {
        let of = |f: &&str| {
            let f = f.trim_start_matches("./").trim_end_matches('/');
            f == "." || path == f || path.strip_prefix(f).is_some_and(|r| r.starts_with('/'))
        };
        paths.iter().any(of)
    };
    let found = changes(dir)?;
    let open: Vec<&str> = (found.iter())
        .filter(|c| c.how == How::Conflict)
        .map(|c| c.path.as_str())
        .collect();
    ensure!(
        open.is_empty(),
        "a merge left a conflict in {}: settle it, and `git add` the file",
        open.join(", ")
    );
    let risky: Vec<&str> = (found.iter())
        .filter(|c| c.how == How::New && within(&c.path) && secret(&c.path))
        .map(|c| c.path.as_str())
        .collect();
    ensure!(
        risky.is_empty(),
        "{} may hold secrets, which stay in the history for ever: put it in .gitignore, or commit \
         it yourself with git",
        risky.join(", ")
    );
    let with = |first: &[&str]| -> Vec<String> {
        let all = first.iter().chain(&["--"]).chain(&paths);
        all.map(|s| s.to_string()).collect()
    };
    let mut add = git(dir);
    // Names, not patterns.
    add.env("GIT_LITERAL_PATHSPECS", "1");
    let out = run(
        {
            add.args(with(&["add", "--all"]));
            add
        },
        "",
    )?;
    ensure!(out.status.success(), "{}", words(&out));
    let mut commit = git(dir);
    commit.env("GIT_LITERAL_PATHSPECS", "1");
    let how = ["commit", "--quiet", "--file", "-"];
    match files {
        // Without names: git finishes a merge only so.
        [] => commit.args(how),
        // Only these, also when others were staged before.
        _ => commit.args(with(&how)),
    };
    let out = run(commit, message.trim())?;
    if !out.status.success() {
        let why = words(&out);
        if why.contains("nothing to commit") || why.contains("no changes added") {
            bail!("nothing changed since the last commit");
        }
        bail!("{why}");
    }
    last(dir).context("no commit was made")
}

/// Push the branch that is checked out to the app's repository in the cloud.
pub fn push(dir: &Path) -> Result<State> {
    let dir = &dir.canonicalize()?;
    let is = state(dir)?;
    let remote = is.remote.context(
        "this project is not connected to an app in Atom Cloud yet: `atom cloud connect`",
    )?;
    let branch = is.branch.context("no branch is checked out")?;
    ensure!(is.last.is_some(), "there is no commit to push yet");
    let (cloud, token) = login::token()?;
    ensure!(
        cloud == remote.cloud,
        "this project's code is in {}, and you are signed in to {cloud}: run `atom login {}`",
        remote.cloud,
        remote.cloud
    );
    let mut push = git(dir);
    // Not among the arguments, which every program here may see. An empty
    // value first takes out what else would be sent there.
    let header = format!("http.{cloud}/.extraHeader");
    push.envs([
        ("GIT_CONFIG_COUNT", "2"),
        ("GIT_CONFIG_KEY_0", header.as_str()),
        ("GIT_CONFIG_VALUE_0", ""),
        ("GIT_CONFIG_KEY_1", header.as_str()),
        (
            "GIT_CONFIG_VALUE_1",
            &format!("Authorization: Basic {}", basic(&token)),
        ),
    ]);
    let to = format!("HEAD:refs/heads/{branch}");
    push.args(["push", "--set-upstream", &remote.name, &to]);
    let out = run(push, "")?;
    if !out.status.success() {
        let why = words(&out);
        if why.contains("fetch first") || why.contains("non-fast-forward") {
            bail!(
                "the cloud has changes on {branch} that are not here: run `git pull --rebase {} \
                 {branch}`, then push again",
                remote.name
            );
        }
        bail!("{why}");
    }
    state(dir)
}

fn basic(token: &str) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    STANDARD.encode(format!("atom:{token}"))
}

/// Answer git, which asks its credential helper what to sign in with.
pub fn credential(what: &str, asked: impl BufRead) -> Result<String> {
    // It also says what to keep and what to forget: `atom` does that itself.
    if what != "get" {
        return Ok(String::new());
    }
    let (mut protocol, mut host) = (String::new(), String::new());
    for line in asked.lines() {
        match line?.split_once('=') {
            Some(("protocol", v)) => protocol = v.into(),
            Some(("host", v)) => host = v.into(),
            Some(_) => {}
            None => break,
        }
    }
    let (cloud, token) = login::token()?;
    ensure!(
        cloud == format!("{protocol}://{host}"),
        "you are signed in to {cloud}, not to {protocol}://{host}: run `atom login \
         {protocol}://{host}`"
    );
    Ok(format!("username=atom\npassword={token}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn an_apps_repository_is_known_by_its_address() {
        let at = |url| read_remote("origin", url).map(|r| (r.cloud, r.workspace, r.app));
        let of = |a: &str, b: &str, c: &str| Some((a.to_string(), b.to_string(), c.to_string()));
        assert_eq!(
            at("http://localhost:9000/git/acme/booking.git"),
            of("http://localhost:9000", "acme", "booking")
        );
        for other in [
            "git@github.com:acme/booking.git",
            "https://github.com/acme/booking.git",
            "http://example.com/git/acme/booking.git",
            "https://example.com/git/acme.git",
        ] {
            assert_eq!(at(other), None, "{other}");
        }
    }

    #[test]
    fn what_changed_is_read_and_secrets_are_known() {
        let said = "?? a b.txt\0 M schema/app.cedar\0D  old\0A  new\0UU both\0";
        let found = read_changes(said);
        let hows: Vec<How> = found.iter().map(|c| c.how).collect();
        assert_eq!(
            hows,
            [How::New, How::Changed, How::Gone, How::New, How::Conflict]
        );
        assert_eq!(found[0].path, "a b.txt");
        for yes in [".env", "deploy/.env.local", "a/server.key", "id_rsa"] {
            assert!(secret(yes), "{yes}");
        }
        for no in [".env.example", "schema/key.cedar", "env.ts"] {
            assert!(!secret(no), "{no}");
        }
    }

    #[test]
    fn a_commit_holds_what_was_named() {
        let dir = std::env::temp_dir().join(format!("proton-code-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        assert!(!state(&dir).unwrap().repository);
        assert!(commit(&dir, "x", &[]).is_err());
        for args in [
            &["init", "--quiet", "--initial-branch", MAIN][..],
            &["config", "user.name", "t"],
            &["config", "user.email", "t@example.com"],
            &["config", "commit.gpgsign", "false"],
            &[
                "remote",
                "add",
                "cloud",
                "https://c.example/git/acme/booking.git",
            ],
        ] {
            say(&dir, args).unwrap();
        }
        for f in ["a", "sub/b", ".env"] {
            fs::write(dir.join(f), "1").unwrap();
        }
        let why = commit(&dir, "All", &[]).unwrap_err().to_string();
        assert!(why.contains(".env may hold secrets"), "{why}");
        let one = commit(&dir, "One\n\nWhy", &["sub".into()]).unwrap();
        assert_eq!(one.message, "One");
        let is = state(&dir).unwrap();
        assert_eq!((is.changed, is.ahead, is.behind), (2, 1, 0));
        assert_eq!(is.remote.unwrap().app, "booking");
        fs::write(dir.join(".gitignore"), ".env\n").unwrap();
        commit(&dir, "Rest", &[]).unwrap();
        let why = commit(&dir, "Again", &[]).unwrap_err().to_string();
        assert!(why.contains("nothing changed"), "{why}");
        assert!(state(&dir.join("sub")).unwrap().within.is_some());
        fs::remove_dir_all(&dir).unwrap();
    }
}

//! `atom ui test`: open each screen as a person of each role, in a browser,
//! and compare what they see with the plan and with what Atom allows them.

pub(crate) mod api;
mod page;
mod sign_in;
pub(crate) mod visits;

use super::browser::Browser;
use super::settings::Settings;
use crate::kept;
use crate::run::compose::{self, Said};
use crate::run::services::State;
use crate::run::{self, database, Event, Runner};
use crate::CLI;
use anyhow::{anyhow, bail, ensure, Context as _, Result};
use proton_core::project;
use proton_core::screens::{Rules, Screen, Screens};
use proton_harness::snapshot::{File, Hashes, Snapshot};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex};
use std::time::Duration;
use visits::{Check, With};

/// The last results, and the pictures beside them.
pub const REPORT: &str = ".proton/ui/report.json";
/// How many screens are open at once, each in a browser of its own.
const AT_ONCE: usize = 3;
/// What the sign-in page is called among the screens.
pub const SIGN_IN: &str = "sign-in";

/// One opening of a screen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visit {
    pub screen: String,
    /// As what, and who: `customer`, `Cora`.
    pub role: String,
    pub person: String,
    pub path: String,
    pub problems: Vec<String>,
    /// What could not be checked.
    pub notes: Vec<String>,
    pub picture: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub visits: Vec<Visit>,
    /// What [`source`] was as each screen was opened.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sources: BTreeMap<String, String>,
}

/// What tools write into `ui/` beside its source, and may write again at any
/// time.
fn made_by_tools(path: &str) -> bool {
    path.starts_with("build/")
        || path.starts_with("out/")
        || path.ends_with(".tsbuildinfo")
        || path.ends_with(".log")
        || path.ends_with("next-env.d.ts")
}

/// The files of the UI's source, by path under `ui/`. Asked for often: only
/// those that changed are read again.
pub(super) fn files(dir: &Path) -> Result<BTreeMap<String, File>> {
    static KNOWN: Mutex<Option<(PathBuf, Hashes)>> = Mutex::new(None);
    let ui = dir.join("ui");
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if known.as_ref().is_none_or(|k| k.0 != ui) {
        *known = Some((ui.clone(), Hashes::default()));
    }
    let hashes = &mut known.as_mut().context("no hashes")?.1;
    let mut files = Snapshot::take_known(&ui, None, hashes)?.0;
    files.retain(|path, _| !made_by_tools(path));
    Ok(files)
}

/// A name for the UI's source as it is now, another once a file in it
/// changes; `None` when it cannot be read.
pub fn source(dir: &Path) -> Option<String> {
    let mut of = DefaultHasher::new();
    for (path, file) in files(dir).ok()? {
        path.hash(&mut of);
        format!("{file:?}").hash(&mut of);
    }
    Some(format!("{:016x}", of.finish()))
}

impl Report {
    pub fn load(dir: &Path) -> Self {
        fs::read_to_string(dir.join(REPORT))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Take the last check away: the UI is made anew.
    pub fn forget(dir: &Path) -> Result<()> {
        match fs::remove_file(dir.join(REPORT)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("removing {REPORT}"))
            }
            _ => Ok(()),
        }
    }

    /// Take what was seen of the screen `id`, opened on the source `now`, for
    /// what was known of it. What was found of the others stays, sign-in too,
    /// which no plan lists. In the order of the plan, sign-in first.
    fn opened(&mut self, plan: &Screens, id: &str, seen: &[Visit], now: &str) {
        let there = |of: &str| of == SIGN_IN || plan.screens.iter().any(|s| s.id == of);
        self.visits.retain(|v| v.screen != id && there(&v.screen));
        self.sources.retain(|of, _| there(of));
        self.visits.extend_from_slice(seen);
        let place = |v: &Visit| plan.screens.iter().position(|s| s.id == v.screen);
        self.visits.sort_by_key(place);
        self.sources.insert(id.into(), now.into());
    }

    /// How many problems a screen has; none when it was never opened.
    pub fn problems(&self, screen: &str) -> Option<usize> {
        // A visit that opened no page (no one with the role) checked nothing.
        let mut of = self
            .visits
            .iter()
            .filter(|v| v.screen == screen && !v.path.is_empty())
            .peekable();
        of.peek()?;
        Some(of.map(|v| v.problems.len()).sum())
    }

    pub fn ok(&self) -> bool {
        self.visits.iter().all(|v| v.problems.is_empty())
    }
}

/// Check `only` these screens, or all; `say` hears how it goes. Uses the app
/// as it runs, else runs it meanwhile. Keeps the results for the project, each
/// screen's as soon as it is done. `compose` is for a run of its own.
pub fn test(
    dir: &Path,
    only: &[String],
    compose: compose::Runs,
    say: &(dyn Fn(String) + Sync),
) -> Result<Report> {
    let dir = &dir.canonicalize()?;
    let plan = super::screens(dir)?;
    for id in only {
        ensure!(
            id == SIGN_IN || plan.screens.iter().any(|s| s.id == *id),
            "there is no screen `{id}`"
        );
    }
    let p = project::load(dir)?;
    let schema = p.schema.as_ref().context("the project does not compile")?;
    let (url, _run) = app(dir, compose, say)?;
    // As it is before the first page opens: a change meanwhile makes what
    // was seen old.
    let now = source(dir).context("ui/ cannot be read")?;
    let folder = dir.join(".proton/ui");
    fs::create_dir_all(&folder)?;
    let matrix = super::plan::matrix(schema);
    let rules = Rules::new(schema, &matrix);
    let people = database::people(&mut crate::reset::connect(dir, p.database)?)?;
    let with = With {
        visitors: visits::visitors(&people, schema, &rules),
        rules,
        plan: &plan,
        phone: Settings::load(dir)?.device == "phone",
        folder,
        url,
        signed: Default::default(),
        say,
    };
    let wanted = |id: &str| only.is_empty() || only.iter().any(|o| o == id);
    let file = dir.join(REPORT);
    if kept::load::<Report>(&file).is_err() {
        // Nothing in it can be kept, and it would stop every check.
        Report::forget(dir)?;
    }
    // Signing in is no screen of the plan.
    let all: Vec<Option<&Screen>> = std::iter::once(None)
        .chain(plan.screens.iter().map(Some))
        .filter(|s| wanted(s.map_or(SIGN_IN, |s| &s.id)))
        .collect();
    let browsers = all.len().min(AT_ONCE);
    let left = Mutex::new(all.into_iter().enumerate());
    let take = || left.lock().unwrap_or_else(|e| e.into_inner()).next();
    let work = || -> Result<Vec<(usize, Vec<Visit>)>> {
        let browser = Browser::start(&dir.join(".proton/browser"))?;
        let mut check = Check {
            with: &with,
            browser,
        };
        let mut out = Vec::new();
        while let Some((at, s)) = take() {
            let seen = match s {
                Some(s) => check.screen(s)?,
                None => Vec::from_iter(check.sign_in()?),
            };
            // An agent may check other screens at the same time.
            kept::update(&file, |r: &mut Report| {
                r.opened(&plan, s.map_or(SIGN_IN, |s| &s.id), &seen, &now);
                Ok(())
            })?;
            out.push((at, seen));
        }
        Ok(out)
    };
    // What stops one stops them all.
    let work = || work().inspect_err(|_| while take().is_some() {});
    let mut seen = std::thread::scope(|scope| -> Result<Vec<_>> {
        let all: Vec<_> = (0..browsers).map(|_| scope.spawn(work)).collect();
        let mut seen = Vec::new();
        for one in all {
            seen.extend(one.join().map_err(|_| anyhow!("the check stopped"))??);
        }
        Ok(seen)
    })?;
    seen.sort_by_key(|(at, _)| *at);
    let visits: Vec<Visit> = seen.into_iter().flat_map(|(_, v)| v).collect();
    // Else a check of nothing would look like one that found nothing.
    if visits.iter().all(|v| v.path.is_empty()) {
        let mut why: Vec<&str> = Vec::new();
        for n in visits.iter().flat_map(|v| &v.notes) {
            if !why.contains(&n.as_str()) {
                why.push(n);
            }
        }
        if why.is_empty() {
            why.push("no one in the database can open a screen");
        }
        bail!(
            "no page was opened, so nothing was checked: {}. Seeds load only into a new \
             database: `{CLI} run --fresh`, or Reset and reseed in Studio's Run tab",
            why.join("; ")
        );
    }
    Ok(Report {
        visits,
        ..Report::default()
    })
}

/// The app's address: where it runs already, or a run of our own.
fn app(
    dir: &Path,
    compose: compose::Runs,
    say: &dyn Fn(String),
) -> Result<(String, Option<Runner>)> {
    if let Ok(url) = fs::read_to_string(dir.join(run::UI_ADDRESS)) {
        // Where nothing answers, the run that wrote it is over.
        let session =
            run::http::port(&url).and_then(|p| api::ask(p, "GET", "/atom/auth/session", &[], ""));
        if let Ok(a) = session {
            ensure!(a.status < 500, "{}", a.body);
            return Ok((url, None));
        }
    }
    ensure!(
        !Settings::load(dir)?.dev.trim().is_empty(),
        "{} has no `dev` command: there is no UI to open yet",
        super::settings::FILE
    );
    say("starting the app".into());
    let (tx, rx) = mpsc::channel();
    let options = run::Options {
        compose,
        ..run::Options::default()
    };
    let runner = Runner::start(dir, options, move |e| {
        let _ = tx.send(e);
    })?;
    let (mut atom, mut ui, mut starting) = (false, None, false);
    let without = |why| say(format!("without the app's other services: {why}"));
    loop {
        match rx.recv_timeout(Duration::from_secs(300)) {
            Ok(Event::Running(_)) => atom = true,
            Ok(Event::Ui(url)) => ui = Some(url),
            Ok(Event::Failed(why)) => bail!("the app does not run: {why}"),
            Ok(Event::NoUi(why)) => bail!("the UI does not run: {why}"),
            Ok(Event::Services(all)) => {
                starting = all.iter().any(|c| c.state == State::Starting);
            }
            Ok(Event::NoServices(why)) => {
                starting = false;
                without(why);
            }
            Ok(Event::Compose(Said::Wrong(why))) => without(why),
            Ok(Event::Compose(Said::Waits(_))) => without(format!(
                "a person has to agree to {} first, with `{CLI} run --accept-services`",
                compose::FILE
            )),
            Ok(_) => {}
            Err(_) => bail!("the app did not start within 5 minutes"),
        }
        if let (true, Some(url), false) = (atom, &ui, starting) {
            return Ok((url.clone(), Some(runner)));
        }
    }
}

/// `atom ui test` in a shell.
pub fn print(report: &Report) {
    for v in &report.visits {
        let mark = match (v.problems.is_empty(), v.path.is_empty()) {
            (false, _) => "\x1b[31m✗\x1b[0m",
            (true, true) => "\x1b[33m!\x1b[0m",
            (true, false) => "\x1b[32m✓\x1b[0m",
        };
        let who = if v.person.is_empty() {
            String::new()
        } else {
            format!(" ({})", v.person)
        };
        println!("{mark} {} as {}{who}", v.screen, v.role);
        for p in &v.problems {
            println!("    {p}");
        }
        for n in &v.notes {
            println!("    note: {n}");
        }
        if let Some(p) = v.picture.as_ref().filter(|_| !v.problems.is_empty()) {
            println!("    picture: {}", p.display());
        }
    }
    let bad = report.visits.iter().filter(|v| !v.problems.is_empty());
    let opened = report.visits.iter().filter(|v| !v.path.is_empty()).count();
    let missed = match report.visits.len() - opened {
        0 => String::new(),
        n => format!(", {n} could not be checked"),
    };
    println!(
        "{opened} pages opened, {} with problems{missed}",
        bad.count()
    );
}

#[cfg(test)]
mod tests {
    use super::page::{Page, LOOK};
    use super::visits::WAIT;
    use super::*;
    use std::io::Write as _;

    #[test]
    fn a_report_tells_unchecked_from_fine() {
        let visit = |screen: &str, problems: &[&str]| Visit {
            screen: screen.into(),
            path: format!("/{screen}"),
            problems: problems.iter().map(|p| p.to_string()).collect(),
            ..Visit::default()
        };
        // No one could open `d`: nothing was checked, so it is not fine.
        let unopened = Visit {
            screen: "d".into(),
            notes: vec!["no one in the database has the role admin".into()],
            ..Visit::default()
        };
        let r = Report {
            visits: vec![
                visit("a", &[]),
                visit("a", &["x", "y"]),
                visit("b", &[]),
                unopened,
            ],
            ..Report::default()
        };
        assert_eq!(
            [
                r.problems("a"),
                r.problems("b"),
                r.problems("c"),
                r.problems("d")
            ],
            [Some(2), Some(0), None, None]
        );
        assert!(!r.ok());
    }

    #[test]
    fn a_check_of_one_screen_keeps_what_was_found_of_the_rest() {
        let plan = Screens::parse(
            "[[screen]]\nid = \"a\"\ntitle = \"A\"\nkind = \"list\"\nmodel = \"Note\"\nroles = [\"admin\"]\n\
             [[screen]]\nid = \"b\"\ntitle = \"B\"\nkind = \"list\"\nmodel = \"Note\"\nroles = [\"admin\"]\n",
        )
        .unwrap();
        let visit = |screen: &str, problem: &str| Visit {
            screen: screen.into(),
            problems: vec![problem.into()],
            ..Visit::default()
        };
        let all = [SIGN_IN, "a", "b", "gone"];
        let report = Report {
            visits: all.map(|id| visit(id, "old")).into(),
            sources: all.map(|id| (id.to_string(), "old".to_string())).into(),
        };
        // What is known once `id` was opened: the problem and the source.
        let after = |id: &str, seen: &[Visit]| {
            let mut r = report.clone();
            r.opened(&plan, id, seen, "new");
            let found = |v: &Visit| format!("{} {}", v.screen, v.problems[0]);
            let visits: Vec<String> = r.visits.iter().map(found).collect();
            let sources: Vec<String> = r.sources.into_values().collect();
            (visits.join(", "), sources.join(" "))
        };
        // Sources by id: `a`, `b`, `sign-in`.
        assert_eq!(
            after("a", &[visit("a", "new")]),
            ("sign-in old, a new, b old".into(), "new old old".into())
        );
        // Nobody could sign in: what was found before says nothing any more.
        assert_eq!(
            after(SIGN_IN, &[]),
            ("a old, b old".into(), "old old new".into())
        );
    }

    #[test]
    fn the_source_is_another_once_a_file_of_its_own_changes() {
        let dir = std::env::temp_dir().join(format!("proton_ui_source_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(source(&dir), None);
        let write = |name: &str, text: &str| {
            let path = dir.join("ui").join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("src/app.tsx", "one");
        let first = source(&dir);
        assert!(first.is_some());
        for made in [
            "node_modules/x/y.js",
            "dist/a.js",
            "build/a.js",
            "x.tsbuildinfo",
        ] {
            write(made, "made");
            assert_eq!(source(&dir), first, "{made}");
        }
        // As long as before, and at once.
        write("src/app.tsx", "two");
        assert_ne!(source(&dir), first);
        write("src/app.tsx", "one");
        assert_eq!(source(&dir), first);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Needs Chrome, Chromium or Edge.
    #[test]
    #[ignore]
    fn a_page_is_read_by_what_a_person_sees() {
        let html = r#"<main data-screen="orders"><h1>Orders</h1>
            <a data-action="create" href="/n">New</a>
            <button data-action="delete" style="display:none">Delete</button>
            <table><tr><th data-field="status">Status</th></tr></table>
            <section data-part="Line"><b data-field="inner">x</b></section>
            <label>Find <input name="q"></label><input name="bare">
            <div style="width:3000px">wide</div></main>
            <script>console.error("broken", 1); fetch("/missing")</script>"#;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut part = [0; 4096];
                let n = std::io::Read::read(&mut s, &mut part).unwrap_or(0);
                let found = part[..n].starts_with(b"GET / ");
                let (status, body) = if found {
                    ("200 OK", html)
                } else {
                    ("404 No", "")
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        let profile = std::env::temp_dir().join(format!("proton_look_{}", std::process::id()));
        let mut b = Browser::start(&profile).unwrap();
        let mut t = b.tab().unwrap();
        b.open(&mut t, &url).unwrap();
        let seen = b.until(&mut t, LOOK, WAIT).unwrap();
        let p: Page = serde_json::from_value(seen).unwrap();
        assert_eq!(p.screen, "orders");
        assert_eq!(p.fields, ["status"]);
        assert_eq!(p.actions, ["create"]);
        assert_eq!(p.parts, ["Line"]);
        assert_eq!(p.unnamed, ["input \"bare\""]);
        assert!(p.wide && !p.token);
        assert_eq!(
            t.wrong,
            ["the console says: broken 1", "/missing answered 404"]
        );
        b.close(t);
        drop(b);
        assert!(fs::read_dir(&profile).unwrap().next().is_none());
        fs::remove_dir(&profile).unwrap();
    }
}

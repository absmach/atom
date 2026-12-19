//! `proton ui test`: open each screen as a person of each role, in a browser,
//! and compare what they see with the plan and with what Atom allows them.

mod api;
mod page;
mod visits;

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// The last results, and the pictures beside them.
pub const REPORT: &str = ".proton/ui/report.json";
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
}

impl Report {
    pub fn load(dir: &Path) -> Self {
        fs::read_to_string(dir.join(REPORT))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// How many problems a screen has; none when it was never opened.
    pub fn problems(&self, screen: &str) -> Option<usize> {
        let mut of = self.visits.iter().filter(|v| v.screen == screen).peekable();
        of.peek()?;
        Some(of.map(|v| v.problems.len()).sum())
    }

    pub fn ok(&self) -> bool {
        self.visits.iter().all(|v| v.problems.is_empty())
    }
}

/// `proton ui test` in a shell.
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
    println!(
        "{} pages opened, {} with problems",
        report.visits.iter().filter(|v| !v.path.is_empty()).count(),
        bad.count()
    );
}

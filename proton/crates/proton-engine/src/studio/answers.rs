//! What a new app is to be: the plan that a person agreed to in Studio, and
//! the file in the project that keeps it for the agent that builds it.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Where the plan is kept, relative to the project.
pub const ANSWERS: &str = ".proton/new-app.md";
const SKIPPED: &str = "(not answered)";

/// One part of the plan, in words.
pub struct Question {
    /// Its name in the drafted plan.
    pub key: &'static str,
    /// Its heading in the file. The proton-new-app skill names these.
    heading: &'static str,
    pub label: &'static str,
    /// What belongs there.
    pub hint: &'static str,
}

pub const QUESTIONS: [Question; 7] = [
    Question {
        key: "app",
        heading: "## The app",
        label: "The app",
        hint: "What it does, and who uses it.",
    },
    Question {
        key: "records",
        heading: "## What it keeps",
        label: "What it keeps",
        hint: "Each kind of record, with its fields.",
    },
    Question {
        key: "access",
        heading: "## Access and relations",
        label: "Who may do what",
        hint: "Each role and what it may do, and how the records relate.",
    },
    Question {
        key: "spaces",
        heading: "## Separate spaces",
        label: "Separate spaces",
        hint: "Who gets a space of their own, closed to the others.",
    },
    Question {
        key: "never",
        heading: "## Must never happen",
        label: "What must never happen",
        hint: "One sentence per line. Each is proved and tested.",
    },
    Question {
        key: "lists",
        heading: "## Main lists",
        label: "Main lists",
        hint: "The lists people open most, in what order. The indexes follow from this.",
    },
    Question {
        key: "outside",
        heading: "## What stays outside Atom",
        label: "What stays outside Atom",
        hint: "What a server of your own does, and keeps in its own database.",
    },
];

const PARTS_HEADING: &str = "## Optional parts";
/// Optional parts of an app, as in the skill's table.
pub const PARTS: [(&str, &str); 6] = [
    ("Groups", "records in nested folders, sites or departments"),
    ("Sharing", "people give others access to single records"),
    ("Teams", "access goes to a set of people at once"),
    (
        "Devices, services or agents",
        "something other than a person signs in",
    ),
    ("Files", "people upload or download documents or images"),
    (
        "Messaging",
        "devices or programs publish and subscribe to topics",
    ),
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answers {
    pub text: [String; QUESTIONS.len()],
    pub parts: [bool; PARTS.len()],
}

impl Answers {
    fn to_markdown(&self) -> String {
        let or_skipped = |s: &str| match s.trim() {
            "" => SKIPPED.to_string(),
            s => s.to_string(),
        };
        let mut out = String::from("# New app: the plan\n");
        for (q, a) in QUESTIONS.iter().zip(&self.text) {
            out.push_str(&format!("\n{}\n\n{}\n", q.heading, or_skipped(a)));
        }
        let parts: Vec<String> = PARTS
            .iter()
            .zip(self.parts)
            .filter(|(_, on)| *on)
            .map(|((name, _), _)| format!("- {name}"))
            .collect();
        out.push_str(&format!(
            "\n{PARTS_HEADING}\n\n{}\n",
            or_skipped(&parts.join("\n"))
        ));
        out
    }

    /// Read back what [`Self::to_markdown`] wrote, or a person changed: a
    /// section may be gone. Only our own headings, in order, start an answer,
    /// so answers may hold Markdown themselves, and even a later heading: one
    /// that a section before it still follows is part of the answer.
    fn parse(text: &str) -> Self {
        let mut answers = Self::default();
        let mut parts = String::new();
        let mut at = None;
        let lines: Vec<&str> = text.lines().collect();
        let headings = QUESTIONS.iter().map(|q| q.heading).chain([PARTS_HEADING]);
        let headings: Vec<&str> = headings.collect();
        for (n, line) in lines.iter().enumerate() {
            let later = &headings[at.map_or(0, |i| i + 1)..];
            let starts = later.iter().position(|h| h == line);
            let gone = |skipped: &usize| !later[..*skipped].iter().any(|h| lines[n..].contains(h));
            if let Some(next) = starts.filter(gone) {
                at = Some(headings.len() - later.len() + next);
            } else if let Some(i) = at {
                let into = answers.text.get_mut(i).unwrap_or(&mut parts);
                into.push_str(line);
                into.push('\n');
            }
        }
        for a in &mut answers.text {
            let t = a.trim();
            *a = if t == SKIPPED { "" } else { t }.to_string();
        }
        for (on, (name, _)) in answers.parts.iter_mut().zip(PARTS) {
            *on = parts.lines().any(|l| l == format!("- {name}"));
        }
        answers
    }

    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(dir.join(ANSWERS))
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let path = dir.join(ANSWERS);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_markdown())
    }
}

#[cfg(test)]
mod tests {
    use super::{Answers, ANSWERS, PARTS, PARTS_HEADING, QUESTIONS, SKIPPED};

    fn filled() -> Answers {
        let mut a = Answers::default();
        a.text[0] = "A shop.\n\n## Notes\n\nwith a heading".into();
        a.text[1] = "{\n  \"order\": { \"total\": 4990 }\n}".into();
        a.text[2] = "Customers read their own orders.\n## The app".into();
        a.parts[1] = true;
        a.parts[3] = true;
        a
    }

    #[test]
    fn answers_survive_the_file() {
        for a in [Answers::default(), filled()] {
            assert_eq!(Answers::parse(&a.to_markdown()), a);
        }
        assert_eq!(Answers::parse("something else"), Answers::default());

        // An answer may hold a line that is a later heading of ours.
        let mut quoting = filled();
        for a in &mut quoting.text {
            *a = format!("more\n{a}").trim().into();
        }
        quoting.text[0] += &format!("\n{}\nand\n{PARTS_HEADING}\nand more", QUESTIONS[4].heading);
        assert_eq!(Answers::parse(&quoting.to_markdown()), quoting);

        let without = filled()
            .to_markdown()
            .replace("## What stays outside Atom\n\n(not answered)\n\n", "");
        assert!(!without.contains("outside"));
        assert_eq!(Answers::parse(&without), filled());
    }

    #[test]
    fn answers_are_saved_in_a_new_folder() {
        let dir = std::env::temp_dir().join(format!("proton-new-app-{}", std::process::id()));
        assert_eq!(Answers::load(&dir), Answers::default());
        filled().save(&dir).unwrap();
        let back = Answers::load(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back, filled());
    }

    #[test]
    fn the_skill_knows_the_file() {
        let skill = include_str!("../../../../plugin/skills/proton-new-app/SKILL.md");
        let headings = QUESTIONS.iter().map(|q| q.heading).chain([PARTS_HEADING]);
        for name in headings.map(|h| h.trim_start_matches("## ")) {
            assert!(skill.contains(&format!("| {name} |")), "{name}");
        }
        for (part, _) in PARTS {
            assert!(skill.contains(&format!("| {part} |")), "{part}");
        }
        assert!(skill.contains(ANSWERS) && skill.contains(SKIPPED));
    }
}

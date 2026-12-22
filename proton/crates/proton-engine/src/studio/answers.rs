//! What a new app needs to know before an agent writes it: the questions, and
//! the file in the project that keeps the answers.

use std::path::Path;

/// Where the answers are kept, relative to the project.
pub const ANSWERS: &str = ".proton/new-app.md";
const SKIPPED: &str = "(not answered)";

/// One question with a text answer.
pub struct Question {
    /// The step it is asked in; step 0 picks the agent.
    pub step: usize,
    /// Its name in the drafted plan.
    pub key: &'static str,
    /// Its heading in the file. The proton-new-app skill names these.
    heading: &'static str,
    pub ask: &'static str,
    pub example: &'static str,
    pub required: bool,
    pub height: f32,
}

pub const STEPS: [&str; 6] = [
    "Agent",
    "Your app",
    "What it keeps",
    "Access and relations",
    "What must never happen",
    "Parts and lists",
];

pub const QUESTIONS: [Question; 6] = [
    Question {
        step: 1,
        key: "app",
        heading: "## The app",
        ask: "Describe your app: what it does, and who uses it.",
        example: "A web shop platform. Merchants run their own shops.\n\
                  Customers order from them. Support staff help with problems.",
        required: true,
        height: 200.,
    },
    Question {
        step: 2,
        key: "records",
        heading: "## What it keeps",
        ask: "Name the kinds of records it keeps, with their fields if you know them. \
              Paste JSON if you have it; use made-up values, not real data or secrets.",
        example: "Order: customer, status (new, paid, shipped), total, lines\n\n\
                  or\n\n\
                  { \"order\": { \"customer_id\": 7, \"status\": \"paid\", \"total\": 4990 } }",
        required: true,
        height: 300.,
    },
    Question {
        step: 3,
        key: "access",
        heading: "## Access and relations",
        ask: "Who may do what, and how do the records relate?",
        example: "An order belongs to a customer and has many lines.\n\
                  Customers see and cancel their own orders.\n\
                  Shop managers read and change every order of their shop.",
        required: true,
        height: 220.,
    },
    Question {
        step: 3,
        key: "spaces",
        heading: "## Separate spaces",
        ask: "Who gets a space of their own, closed to the others? (optional)",
        example: "Each shop. Anyone may sign up and open one.",
        required: false,
        height: 70.,
    },
    Question {
        step: 4,
        key: "never",
        heading: "## Must never happen",
        ask: "One sentence per line. Each is proved and tested.",
        example: "A customer never sees another customer's order.\n\
                  Support reads orders but never changes one.\n\
                  Nobody gives themselves a role.",
        required: false,
        height: 220.,
    },
    Question {
        step: 5,
        key: "lists",
        heading: "## Main lists",
        ask: "Which lists do people open most, in what order, and how long do they get? \
              The indexes follow from this.",
        example: "Open orders of a shop, newest first, up to a million.",
        required: false,
        height: 110.,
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answers {
    pub text: [String; QUESTIONS.len()],
    pub parts: [bool; PARTS.len()],
}

impl Answers {
    /// Whether every required question of `step` has an answer.
    pub fn complete(&self, step: usize) -> bool {
        QUESTIONS
            .iter()
            .zip(&self.text)
            .all(|(q, a)| q.step != step || !q.required || !a.trim().is_empty())
    }

    fn to_markdown(&self) -> String {
        let or_skipped = |s: &str| match s.trim() {
            "" => SKIPPED.to_string(),
            s => s.to_string(),
        };
        let mut out = String::from("# New app: the answers\n");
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

    /// Read back what [`Self::to_markdown`] wrote. Only our own headings, in
    /// order, start an answer, so answers may hold Markdown themselves.
    fn parse(text: &str) -> Self {
        let mut answers = Self::default();
        let mut parts = String::new();
        let mut at = None;
        for line in text.lines() {
            let next = at.map_or(0, |i| i + 1);
            let heading = QUESTIONS.get(next).map_or(PARTS_HEADING, |q| q.heading);
            if next <= QUESTIONS.len() && line == heading {
                at = Some(next);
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
    fn only_required_questions_hold_a_step() {
        let mut a = Answers::default();
        assert_eq!(
            [1, 2, 3, 4, 5].map(|s| a.complete(s)),
            [false, false, false, true, true]
        );
        a.text[2] = " \n".into();
        assert!(!a.complete(3));
        a.text[2] = "Everyone reads.".into();
        assert!(a.complete(3));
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

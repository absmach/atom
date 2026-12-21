//! Whole turns with a stand-in for Pi: a script that prints what Pi prints.
#![cfg(target_os = "linux")]

use proton_harness::event::{Change, Event, Outcome};
use proton_harness::launch::Tools;
use proton_harness::store::{Status, Store};
use proton_harness::turn::{self, Checked, Checks, Request};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Its prompt is the script it runs.
const PI: &str = r#"#!/bin/sh
echo '{"type":"session","id":"s1"}'
for prompt; do :; done
case "$prompt" in *"checks on your work"*) prompt="echo repair >> asked; [ -f stubborn ] || echo good > rule";; esac
eval "$prompt"
echo '{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"ok"}],"stopReason":"stop"}}'
"#;

/// `rule` must not say `bad`, and a person has to agree to `wide`.
struct Rule(PathBuf);

impl Checks for Rule {
    fn check(&self) -> Checked {
        let rule = fs::read_to_string(self.0.join("rule")).unwrap_or_default();
        let found = |word: &str| match rule.contains(word) {
            true => vec![format!("the rule is {word}")],
            false => Vec::new(),
        };
        Checked {
            problems: found("bad"),
            held: found("wide"),
        }
    }
}

struct Case {
    root: PathBuf,
    store: Store,
}

impl Case {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("harness-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let app = root.join("app");
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("rule"), "good\n").unwrap();
        let store = Store::of(&app);
        Self { root, store }
    }

    fn run(&self, request: Request, stop: &AtomicBool) -> anyhow::Result<(Outcome, Vec<Event>)> {
        let tools = Tools {
            server: "true".into(),
            plugin: self.root.clone(),
        };
        let mut events = Vec::new();
        let checks = Rule(self.store.dir().into());
        let turn = turn::run(&self.store, &tools, &checks, &request, stop, &mut |e| {
            events.push(e.clone())
        })?;
        match turn.status {
            Status::Ended(o) => Ok((o, events)),
            other => panic!("{other:?}"),
        }
    }

    fn rule(&self) -> String {
        fs::read_to_string(self.store.dir().join("rule")).unwrap()
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// One test, since the stand-in is found on the PATH of the whole process.
#[test]
fn turns() {
    let bin = std::env::temp_dir().join(format!("harness-bin-{}", std::process::id()));
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("pi"), PI).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    fs::set_permissions(bin.join("pi"), mode).unwrap();
    let path = std::env::var("PATH").unwrap();
    std::env::set_var("PATH", format!("{}:{path}", bin.display()));
    let go = AtomicBool::new(false);

    let c = Case::new("repair");
    let (outcome, events) = c.run(Request::new("pi", "echo bad > rule"), &go).unwrap();
    assert_eq!(outcome, Outcome::Done);
    assert!(events.contains(&Event::Repair { round: 1 }), "{events:?}");
    assert_eq!(c.rule(), "good\n");
    // The rule is as it was: only what the script noted is left.
    assert_eq!(
        c.store.changes(1).unwrap(),
        [("asked".into(), Change::Added)]
    );
    c.store.undo(1, false).unwrap();
    assert!(!c.store.dir().join("asked").exists());
    assert!(c.store.undo(1, false).is_err(), "it is undone already");

    let c = Case::new("limit");
    let stubborn = Request::new("pi", "touch stubborn; echo bad > rule");
    assert_eq!(c.run(stubborn, &go).unwrap().0, Outcome::Failing);
    let asked = fs::read_to_string(c.store.dir().join("asked")).unwrap();
    assert_eq!(asked.lines().count(), 3);
    // What failed before a turn is not the turn's.
    let (outcome, events) = c.run(Request::new("pi", "touch other"), &go).unwrap();
    assert_eq!(outcome, Outcome::Done);
    assert!(events
        .iter()
        .any(|e| matches!(e, Event::Checked { before: 1, .. })));
    assert!(c.store.undo(1, false).is_err(), "turn 2 comes first");
    c.store.undo(2, false).unwrap();
    fs::write(c.store.dir().join("rule"), "mine").unwrap();
    assert!(c.store.undo(1, false).is_err(), "it would lose my change");
    c.store.undo(1, true).unwrap();
    assert_eq!(c.rule(), "good\n");

    let c = Case::new("person");
    let wide = || Request::new("pi", "echo wide > rule");
    assert_eq!(c.run(wide(), &go).unwrap().0, Outcome::Waiting);
    assert!(c.run(wide(), &go).is_err(), "a person comes first");
    c.store.accept(1).unwrap();
    let on = Request {
        after: Some(1),
        ..Request::new("pi", "true")
    };
    c.run(on, &go).unwrap();
    assert_eq!(c.store.turn(2).unwrap().conversation.as_deref(), Some("s1"));

    let c = Case::new("end");
    let slow = Request {
        within: Duration::from_millis(700),
        ..Request::new("pi", "echo bad > rule; sleep 4712")
    };
    assert_eq!(c.run(slow, &go).unwrap().0, Outcome::OutOfTime);
    c.store.undo(1, false).unwrap();
    assert_eq!(c.rule(), "good\n");
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(500));
            stop.store(true, Ordering::Relaxed);
        });
        // In a group of its own, as some agents start commands.
        let slow = Request::new("pi", "setsid sleep 4712 & wait");
        assert_eq!(c.run(slow, &stop).unwrap().0, Outcome::Stopped);
    });
    let left = std::process::Command::new("pgrep")
        .args(["-f", "sleep 4712"])
        .output();
    assert_eq!(left.unwrap().stdout, b"");
    let (outcome, events) = c
        .run(Request::new("pi", "echo oh no >&2; exit 1"), &go)
        .unwrap();
    assert_eq!(outcome, Outcome::Failed);
    let said = Event::Failure {
        message: "oh no".into(),
    };
    assert!(events.contains(&said), "{events:?}");
    fs::remove_dir_all(bin).unwrap();
}

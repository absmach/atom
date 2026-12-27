//! Whole turns with a stand-in for Pi: a script that prints what Pi prints.
#![cfg(target_os = "linux")]

use proton_harness::event::{Change, Event, Outcome};
use proton_harness::launch::Tools;
use proton_harness::store::{Choose, Evidence, Status, Store};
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

    fn path(&self, name: &str) -> PathBuf {
        self.store.dir().join(name)
    }

    /// As if whoever ran turn `id` died after its last round.
    fn die(&self, id: u64) {
        let at = self.path(&format!(".proton/turns/{id}"));
        fs::remove_file(at.join("after.json")).unwrap();
        let turn = at.join("turn.json");
        let mut t: serde_json::Value = serde_json::from_slice(&fs::read(&turn).unwrap()).unwrap();
        t["status"] = "running".into();
        t["ended"] = serde_json::Value::Null;
        fs::write(&turn, serde_json::to_vec(&t).unwrap()).unwrap();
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
        within: Some(Duration::from_millis(700)),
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

    approval_whatever_the_end(&go);
    recovery();
    fs::remove_dir_all(bin).unwrap();
}

/// A turn that widens access waits for a person however it ended.
fn approval_whatever_the_end(go: &AtomicBool) {
    let slow = |prompt| Request {
        within: Some(Duration::from_millis(700)),
        ..Request::new("pi", prompt)
    };
    let ends: [(&str, Request, Outcome); 3] = [
        (
            "failing",
            Request::new("pi", "touch stubborn; echo wide bad > rule"),
            Outcome::Failing,
        ),
        (
            "late",
            slow("echo wide > rule; sleep 4712"),
            Outcome::OutOfTime,
        ),
        (
            "failed",
            Request::new("pi", "echo wide > rule; exit 1"),
            Outcome::Failed,
        ),
    ];
    for (name, request, end) in ends {
        let c = Case::new(name);
        assert_eq!(c.run(request, go).unwrap().0, end, "{name}");
        let turn = c.store.turn(1).unwrap();
        assert_eq!(turn.held, ["the rule is wide"], "{name}");
        let next = c.run(Request::new("pi", "true"), go);
        assert!(
            next.unwrap_err().to_string().contains("waits for a person"),
            "{name}"
        );
        c.store.accept(1).unwrap();
        assert!(c.store.accept(1).is_err(), "{name}: accepted already");
        c.run(Request::new("pi", "true"), go).unwrap();
    }

    let c = Case::new("stopped");
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(500));
            stop.store(true, Ordering::Relaxed);
        });
        let wide = Request::new("pi", "echo wide > rule; sleep 4712");
        assert_eq!(c.run(wide, &stop).unwrap().0, Outcome::Stopped);
    });
    assert!(
        c.run(Request::new("pi", "true"), go).is_err(),
        "stopped, still held"
    );
    c.store.undo(1, false).unwrap();
    c.run(Request::new("pi", "true"), go).unwrap();

    // Changed back by the end: nothing is left to agree to.
    let c = Case::new("back");
    let back = Request::new("pi", "echo wide > rule; touch stubborn; echo good > rule");
    assert_eq!(c.run(back, go).unwrap().0, Outcome::Done);
    assert!(c.store.turn(1).unwrap().held.is_empty());
}

/// A turn whose runner died: what it left is not known for sure.
fn recovery() {
    let go = AtomicBool::new(false);
    let c = Case::new("died");
    c.run(
        Request::new("pi", "echo changed > rule; echo x > made"),
        &go,
    )
    .unwrap();
    c.die(1);
    // Later than the turn's last sign of life, by the clock of the disk.
    std::thread::sleep(Duration::from_millis(1100));
    fs::write(c.path("notes.md"), "mine").unwrap();
    fs::write(c.path("made"), "mine too").unwrap();
    // Before it, unseen by the turn: its last round, maybe.
    fs::write(c.path("quiet"), "?").unwrap();
    let old = std::process::Command::new("touch")
        .args(["-d", "@1000000000"])
        .arg(c.path("quiet"))
        .status();
    assert!(old.unwrap().success());

    let next = c.run(Request::new("pi", "true"), &go).unwrap_err();
    assert!(next.to_string().contains("interrupted"), "{next}");
    assert_eq!(c.store.turn(1).unwrap().status, Status::Interrupted);
    let undo = c.store.undo(1, false).unwrap_err().to_string();
    assert!(undo.contains("proton agent recover 1"), "{undo}");
    assert!(c.path("notes.md").exists(), "undo touched nothing");

    let plan = c.store.recovery(1).unwrap();
    let of = |p: &str| {
        plan.iter()
            .find(|d| d.path == p)
            .map(|d| (d.evidence, d.restore))
    };
    assert_eq!(of("rule"), Some((Evidence::Turns, true)));
    assert_eq!(of("made"), Some((Evidence::ChangedSince, false)));
    assert_eq!(of("notes.md"), Some((Evidence::Later, false)));
    assert_eq!(of("quiet"), Some((Evidence::Unknown, false)));
    assert_eq!(plan.len(), 4, "{plan:?}");

    let put = c.store.recover(1, Choose::Surely).unwrap();
    assert_eq!(
        put.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(),
        ["rule"]
    );
    assert_eq!(c.rule(), "good\n");
    assert_eq!(fs::read_to_string(c.path("made")).unwrap(), "mine too");
    assert!(c.path("notes.md").exists());
    assert_eq!(c.store.turn(1).unwrap().status, Status::Recovered);
    assert!(c.store.waiting().is_none(), "recovered, it holds no one up");

    // A recovery is undone too.
    assert_eq!(c.store.unrecover(1).unwrap(), ["rule"]);
    assert_eq!(c.rule(), "changed\n");
    assert_eq!(c.store.turn(1).unwrap().status, Status::Interrupted);
    let named = ["made".to_string()];
    c.store.recover(1, Choose::Only(&named)).unwrap();
    assert!(!c.path("made").exists(), "made by the turn, so gone");
    assert_eq!(c.rule(), "changed\n");
    let none = ["nowhere".to_string()];
    fs::write(c.path("made"), "again").unwrap();
    assert!(c.store.unrecover(1).is_err(), "it would lose the new made");
    fs::remove_file(c.path("made")).unwrap();
    c.store.unrecover(1).unwrap();
    assert!(c.store.recover(1, Choose::Only(&none)).is_err());
    c.store.recover(1, Choose::All).unwrap();
    assert!(!c.path("notes.md").exists() && !c.path("quiet").exists());
    assert!(
        c.store.unrecover(1).is_ok(),
        "undone by recovery, it comes back"
    );
    assert!(c.path("notes.md").exists());
    c.store.recover(1, Choose::All).unwrap();
    assert_eq!(c.store.turn(1).unwrap().status, Status::Undone);
    c.run(Request::new("pi", "true"), &go).unwrap();

    // A record that cannot be read is no record.
    let c = Case::new("corrupt");
    c.run(Request::new("pi", "echo changed > rule"), &go)
        .unwrap();
    fs::write(c.path(".proton/turns/1/after.json"), "{").unwrap();
    fs::write(c.path("notes.md"), "mine").unwrap();
    assert!(c.store.undo(1, false).is_err());
    assert!(c.store.undo(1, true).is_err(), "not even by force");
    assert!(c.path("notes.md").exists());
    assert!(
        c.store.changes(1).is_ok(),
        "the last round's record stands in"
    );

    // While an agent is at work, nothing is recovered.
    let c = Case::new("alive");
    std::thread::scope(|s| {
        s.spawn(|| c.run(Request::new("pi", "sleep 1"), &go).unwrap());
        std::thread::sleep(Duration::from_millis(400));
        assert!(c.store.recover(1, Choose::All).is_err());
        assert!(c.store.recovery(1).is_ok(), "looking changes nothing");
    });
}

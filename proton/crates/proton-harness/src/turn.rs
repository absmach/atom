//! One turn: the agent is asked, what it did is checked, and what fails goes
//! back to it a few times.

use crate::agents::{Ask, Reader};
use crate::event::{Event, Outcome};
use crate::launch::{self, Begin, Tools};
use crate::process::{self, Group};
use crate::snapshot::{Hashes, Snapshot};
use crate::store::{self, Status, Store, Turn};
use anyhow::{anyhow, bail, Result};
use std::io::{BufRead as _, BufReader, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

/// What the files are held to.
pub trait Checks {
    fn check(&self) -> Checked;
}

#[derive(Default)]
pub struct Checked {
    /// What is wrong, each in words an agent can act on.
    pub problems: Vec<String>,
    /// What is not wrong, but not an agent's to decide.
    pub held: Vec<String>,
}

pub struct Request<'a> {
    /// `opencode`, `pi`, `claude` or `codex`.
    pub agent: &'a str,
    pub model: Option<&'a str>,
    pub prompt: &'a str,
    /// What a person asked, where the prompt says more than that.
    pub asked: Option<&'a str>,
    /// A turn whose conversation goes on.
    pub after: Option<u64>,
    /// How often what fails goes back.
    pub repairs: u32,
    /// For all of it, the checks too. None where a person sees it work, and
    /// can stop it.
    pub within: Option<Duration>,
}

impl<'a> Request<'a> {
    pub fn new(agent: &'a str, prompt: &'a str) -> Self {
        Self {
            agent,
            model: None,
            prompt,
            asked: None,
            after: None,
            repairs: 3,
            within: None,
        }
    }
}

/// Run a turn. Whatever comes of it, the files before it are kept, so it can
/// be undone; an error means that it never began.
pub fn run(
    store: &Store,
    tools: &Tools,
    checks: &dyn Checks,
    request: &Request,
    stop: &AtomicBool,
    say: &mut dyn FnMut(&Event),
) -> Result<Turn> {
    let _lock = store.lock()?;
    store.settle_held()?;
    if let Some(t) = store.waiting() {
        if t.status == Status::Interrupted {
            bail!(
                "turn {} was interrupted, so what it left is not known. Recover it \
                 (`proton agent recover {}`), undo it, or accept what it left first",
                t.id,
                t.id
            );
        }
        bail!(
            "turn {} waits for a person: {}. Accept or undo it first",
            t.id,
            t.held.join("; ")
        );
    }
    let before = request.after.map(|id| store.turn(id)).transpose()?;
    if let Some(b) = &before {
        if b.agent != request.agent {
            bail!("turn {} was {}'s: only it can go on with it", b.id, b.agent);
        }
        if b.conversation.is_none() {
            bail!("turn {} has no conversation to go on with", b.id);
        }
    }
    // Fails here when the agent is not installed, before anything is kept.
    launch::command(request.agent, store.dir(), tools, Begin::New(None)).map_err(|e| anyhow!(e))?;
    let mut hashes = Hashes::default();
    let (turn, files) = store.begin(
        Turn {
            id: 0,
            agent: request.agent.into(),
            model: request.model.map(Into::into),
            prompt: request.asked.unwrap_or(request.prompt).into(),
            conversation: before.and_then(|b| b.conversation),
            after: request.after,
            status: Status::Running,
            began: store::now(),
            ended: None,
            held: Vec::new(),
            accepted: false,
        },
        &mut hashes,
    )?;
    let mut log = store.log(turn.id)?;
    let mut running = Running {
        store,
        tools,
        request,
        stop,
        deadline: request.within.map(|t| Instant::now() + t),
        turn,
        checked: None,
        hashes,
        say: &mut |e| {
            // A full disk must not end the turn, which can still be undone.
            let _ = store::note(&mut log, e);
            say(e);
        },
    };
    let mut told: Vec<(String, _)> = Vec::new();
    running.tell(Event::Started {
        turn: running.turn.id,
        agent: request.agent.into(),
    });
    // What fails already is not this turn's to repair.
    let old = checks.check().problems;
    let outcome = running
        .work(checks, &old, &files, &mut told)
        .unwrap_or_else(|e| {
            running.tell(Event::Failure {
                message: format!("{e:#}"),
            });
            Outcome::Failed
        });
    // Again, for a turn that was stopped midway.
    let after = running.files()?;
    running.changed(&files, &after, &mut told);
    // However it ended, what it left is checked: what a person has to agree
    // to is held, even when the agent failed, was stopped or ran out of time.
    if after == files {
        running.turn.held.clear();
    } else if running.checked.as_ref() != Some(&after) {
        running.check(checks, &old);
    }
    let outcome = match outcome {
        Outcome::Done if !running.turn.held.is_empty() => Outcome::Waiting,
        outcome => outcome,
    };
    running.turn.status = Status::Ended(outcome);
    running.turn.ended = Some(store::now());
    store.finish(&running.turn, &after)?;
    running.tell(Event::End { outcome });
    let turn = running.turn;
    store.prune()?;
    Ok(turn)
}

struct Running<'a> {
    store: &'a Store,
    tools: &'a Tools,
    request: &'a Request<'a>,
    stop: &'a AtomicBool,
    deadline: Option<Instant>,
    turn: Turn,
    /// The files as the checks last saw them.
    checked: Option<Snapshot>,
    /// Of the files read before, so that each round reads only those that
    /// changed.
    hashes: Hashes,
    say: &'a mut dyn FnMut(&Event),
}

impl Running<'_> {
    fn tell(&mut self, mut e: Event) {
        // Agents name files from the root of the disk.
        if let Event::Tool { about, .. } = &mut e {
            *about = about.replace(&format!("{}/", self.store.dir().display()), "");
        }
        (self.say)(&e);
    }

    /// The files as they are now.
    fn files(&mut self) -> Result<Snapshot> {
        Snapshot::take_known(self.store.dir(), None, &mut self.hashes)
    }

    /// Why it has to end now, when it does.
    fn over(&self) -> Option<Outcome> {
        if self.stop.load(Ordering::Relaxed) {
            return Some(Outcome::Stopped);
        }
        let late = self.deadline.is_some_and(|d| Instant::now() >= d);
        late.then_some(Outcome::OutOfTime)
    }

    /// Check the files as they are: what fails that did not before.
    fn check(&mut self, checks: &dyn Checks, old: &[String]) -> Vec<String> {
        self.tell(Event::Checking);
        let files = self.files().ok();
        let Checked { problems, held } = checks.check();
        let (before, problems): (Vec<_>, Vec<_>) =
            problems.into_iter().partition(|p| old.contains(p));
        self.turn.held.clone_from(&held);
        self.checked = files;
        self.tell(Event::Checked {
            problems: problems.clone(),
            before: before.len(),
            held,
        });
        problems
    }

    fn work(
        &mut self,
        checks: &dyn Checks,
        old: &[String],
        files: &Snapshot,
        told: &mut Vec<(String, crate::event::Change)>,
    ) -> Result<Outcome> {
        let mut prompt = self.request.prompt.to_owned();
        for round in 0.. {
            if let Some(outcome) = self.ask(&prompt)? {
                return Ok(outcome);
            }
            let now = self.files()?;
            // Should whoever runs this die, what the last round left is known.
            let _ = self.store.seen(self.turn.id, &now);
            self.changed(files, &now, told);
            if files == &now {
                return Ok(Outcome::Done);
            }
            let problems = self.check(checks, old);
            if let Some(outcome) = self.over() {
                return Ok(outcome);
            }
            if problems.is_empty() {
                return Ok(Outcome::Done);
            }
            if round == self.request.repairs {
                return Ok(Outcome::Failing);
            }
            self.tell(Event::Repair { round: round + 1 });
            prompt = format!(
                "The checks on your work found this:\n\n- {}\n\nRepair it. Do not remove or weaken \
                 a test, a property or a rule to make a check pass; if one is wrong, say so and \
                 leave it.",
                problems.join("\n- ")
            );
        }
        unreachable!("the rounds have a limit")
    }

    /// Say which files are not as they were, each change once.
    fn changed(
        &mut self,
        before: &Snapshot,
        now: &Snapshot,
        told: &mut Vec<(String, crate::event::Change)>,
    ) {
        for (path, change) in before.changes(now) {
            if !told.contains(&(path.clone(), change)) {
                told.push((path.clone(), change));
                self.tell(Event::File { path, change });
            }
        }
    }

    /// Ask the agent, and stay until it is done; how the turn ends, when it
    /// ends with this.
    fn ask(&mut self, prompt: &str) -> Result<Option<Outcome>> {
        let conversation = self.turn.conversation.clone();
        let ask = Ask {
            prompt,
            conversation: conversation.as_deref(),
            model: self.request.model,
        };
        let how = launch::command(
            &self.turn.agent,
            self.store.dir(),
            self.tools,
            Begin::Ask(&ask),
        )
        .map_err(|e| anyhow!(e))?;
        let mut command = process::command(Path::new(&how.program));
        command.args(&how.args).current_dir(&how.cwd).envs(&how.env);
        let mut agent = Group::start(command)?;
        let (send, lines) = channel();
        let said = send.clone();
        let out = agent.stdout.take();
        std::thread::spawn(move || {
            each_line(out, |l| drop(said.send(Ok(l))));
        });
        let err = agent.stderr.take();
        std::thread::spawn(move || {
            each_line(err, |l| drop(send.send(Err(l))));
        });
        let mut reader = Reader::of(&self.turn.agent);
        let (mut complained, mut failed) = (String::new(), None);
        loop {
            if let Some(outcome) = self.over() {
                return Ok(Some(outcome));
            }
            match lines.recv_timeout(Duration::from_millis(100)) {
                Ok(Ok(line)) => {
                    for e in reader.line(&line) {
                        match &e {
                            Event::Conversation { id } => {
                                if self.turn.conversation.as_ref() == Some(id) {
                                    continue;
                                }
                                self.turn.conversation = Some(id.clone());
                                self.store.save(&self.turn)?;
                            }
                            Event::Failure { message } => failed = Some(message.clone()),
                            _ => {}
                        }
                        self.tell(e);
                    }
                }
                Ok(Err(line)) => {
                    if !line.trim().is_empty() {
                        complained = line;
                    }
                }
                // Something it started may still hold its output open.
                Err(RecvTimeoutError::Timeout) if agent.ended() => break,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        let well = loop {
            if let Some(status) = agent.try_wait()? {
                break status.success();
            }
            if let Some(outcome) = self.over() {
                return Ok(Some(outcome));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if well && reader.finished {
            return Ok(None);
        }
        // Said already, when the agent itself had words for it.
        if failed.is_none() {
            let message = match complained.is_empty() {
                true => "the agent ended without finishing".into(),
                false => complained,
            };
            self.tell(Event::Failure { message });
        }
        Ok(Some(Outcome::Failed))
    }
}

pub(crate) fn each_line(from: Option<impl Read>, mut then: impl FnMut(String)) {
    let Some(from) = from else { return };
    let mut from = BufReader::new(from);
    let mut line = Vec::new();
    while from.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
        then(String::from_utf8_lossy(&line).trim_end().to_owned());
        line.clear();
    }
}

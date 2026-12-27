//! The project's own services beside the app, from its `compose.yaml`: started
//! once Atom runs, or before it when Atom waits for them, and again only when
//! they change. Atom may start again meanwhile.

use super::process::{Beside, Log, Process};
use super::{Event, Tell};
use crate::stack::{self, Service};
use anyhow::{ensure, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// From the best to the worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    /// It ended by itself, and well.
    Done,
    Starting,
    Unhealthy,
    /// It ends each time it is started.
    Restarting,
    /// It ended with this code.
    Failed(i64),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Container {
    pub name: String,
    pub state: State,
    /// Where it answers on this machine, `address:port→port`.
    pub ports: Vec<String>,
}

/// Each service of the Compose file, about to start.
pub fn starting(file: &Value) -> Vec<Container> {
    let names = file["services"].as_object().into_iter().flatten();
    let start = |(name, _): (&String, _)| Container {
        name: name.clone(),
        state: State::Starting,
        ports: Vec::new(),
    };
    names.map(start).collect()
}

/// They have one file in the stack.
const STACK: &str = "services";

pub struct Services {
    dir: PathBuf,
    /// The Compose file they run by.
    runs: Option<Value>,
    server: Option<Beside>,
}

impl Services {
    pub fn new(dir: &Path) -> Self {
        let mut new = Self {
            dir: dir.to_path_buf(),
            runs: None,
            server: None,
        };
        // What a run left that was cut off, whatever the project names now.
        new.stop();
        new
    }

    pub fn stop(&mut self) {
        self.server = None;
        self.runs = None;
        Service::new(&self.dir, STACK).remove_all();
    }

    /// Get those ready that Atom waits for, `before` it, unless they run: a
    /// download or a build may take long. Docker Compose starts them with it.
    pub fn prepare(&mut self, file: Option<&Value>, before: &[String], log: &Log) -> Result<()> {
        let Some(file) = file.filter(|f| !before.is_empty() && self.runs.as_ref() != Some(*f))
        else {
            return Ok(());
        };
        self.stop();
        log(format!("Atom waits for {}", before.join(", ")));
        let service = Service::new(&self.dir, STACK);
        service.put(file)?;
        service.ask(&with(&["create", "--build"], before))
    }

    /// Have `log` hear the last that those said which Atom waits for.
    pub fn last_words(&self, before: &[String], log: &Log) {
        let service = Service::new(&self.dir, STACK);
        let args = with(&["logs", "--no-color", "--tail", "20"], before);
        if let Ok(mut p) = Process::start(service.attached(&args), log) {
            let _ = p.finish(&AtomicBool::new(false));
        }
    }

    /// Run what `file` says, in place of what ran before, unless it is that.
    /// Those `before` Atom may be there already, and stay while it needs them.
    pub fn follow(&mut self, file: Option<&Value>, before: &[String], tell: &Tell) {
        if file == self.runs.as_ref() {
            return;
        }
        if self.runs.is_some() || before.is_empty() {
            self.stop();
        }
        self.runs = file.cloned();
        let (Some(file), tell) = (file.cloned(), tell.clone()) else {
            return tell(Event::Services(Vec::new()));
        };
        let service = Service::new(&self.dir, STACK);
        let names = starting(&file).into_iter().map(|c| c.name);
        let others: Vec<String> = names.filter(|n| !before.contains(n)).collect();
        self.server = Some(Beside::start(move |stopping| {
            if let Err(e) = serve(&service, &file, &tell, stopping) {
                tell(Event::NoServices(format!("{e:#}")));
                // None named would be all.
                if !others.is_empty() {
                    let _ = service.ask(&with(&["rm", "-sfv"], &others));
                }
            }
        }));
    }
}

fn with<'a>(args: &[&'a str], services: &'a [String]) -> Vec<&'a str> {
    let services = services.iter().map(String::as_str);
    args.iter().copied().chain(services).collect()
}

fn serve(service: &Service, file: &Value, tell: &Tell, stopping: &AtomicBool) -> Result<()> {
    let mut said = starting(file);
    tell(Event::Services(said.clone()));
    let heard = tell.clone();
    let log: Log = Arc::new(move |line| heard(Event::Log(line)));
    let names: Vec<&str> = said.iter().map(|c| c.name.as_str()).collect();
    log(format!("Starting {}", names.join(", ")));
    service.put(file)?;
    let mut p = Process::start(service.attached(&["up", "--no-color", "--build"]), &log)?;
    while !stopping.load(Ordering::Relaxed) {
        let ended = p.ended();
        let now = look(&service.stack(), &said)?;
        let starting = now.iter().any(|c| c.state == State::Starting);
        if now != said {
            said = now;
            tell(Event::Services(said.clone()));
        }
        if ended {
            // Each may have ended by itself; else Docker says what is wrong.
            ensure!(!starting, "{}", p.why());
            break;
        }
        for _ in 0..if starting { 5 } else { 50 } {
            if !stopping.load(Ordering::Relaxed) && !p.ended() {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Ok(())
}

/// How `services` are now, in the Compose project `stack`.
fn look(stack: &str, services: &[Container]) -> Result<Vec<Container>> {
    let said = stack::docker(&[
        "ps",
        "-a",
        "--filter",
        &format!("label=com.docker.compose.project={stack}"),
        "--filter",
        "label=com.docker.compose.oneoff=False",
        "--format",
        "{{.Label \"com.docker.compose.service\"}}\t{{.State}}\t{{.Status}}\t{{.Ports}}",
    ])?;
    let of = |name: &str| {
        let lines = said.lines().filter_map(|l| l.split_once('\t'));
        let each = lines.filter(|(service, _)| *service == name);
        let each = each.map(|(_, l)| read(l));
        // The worst, of a service with several containers.
        let worst = each.max_by_key(|(state, _)| *state);
        let (state, ports) = worst.unwrap_or((State::Starting, Vec::new()));
        Container {
            name: name.into(),
            state,
            ports,
        }
    };
    Ok(services.iter().map(|c| of(&c.name)).collect())
}

/// `running\tUp 2 minutes (healthy)\t127.0.0.1:6379->6379/tcp`
fn read(line: &str) -> (State, Vec<String>) {
    let mut each = line.split('\t');
    let mut next = || each.next().unwrap_or_default();
    let (state, status, ports) = (next(), next(), next());
    let code = || status.split(['(', ')']).nth(1)?.parse().ok();
    let state = match state {
        "running" if status.contains("(health: starting)") => State::Starting,
        "running" if status.contains("(unhealthy)") => State::Unhealthy,
        "running" | "paused" => State::Running,
        "restarting" => State::Restarting,
        "exited" | "dead" => match code() {
            Some(0) => State::Done,
            code => State::Failed(code.unwrap_or(-1)),
        },
        _ => State::Starting,
    };
    let published = ports.split(", ").filter(|p| p.contains("->"));
    let mut ports: Vec<String> = published
        // The same again, for IPv6.
        .filter(|p| !p.starts_with('['))
        .map(|p| p.replace("->", "→").trim_end_matches("/tcp").into())
        .collect();
    ports.sort();
    (state, ports)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_says_how_a_service_is() {
        let state = |line: &str| read(line).0;
        assert_eq!(state("running\tUp 3 seconds\t"), State::Running);
        assert_eq!(
            state("running\tUp 1 second (health: starting)\t"),
            State::Starting
        );
        assert_eq!(state("running\tUp 1 hour (unhealthy)\t"), State::Unhealthy);
        assert_eq!(state("exited\tExited (0) 1 second ago\t"), State::Done);
        assert_eq!(
            state("exited\tExited (137) 1 second ago\t"),
            State::Failed(137)
        );
        assert_eq!(state("created\tCreated\t"), State::Starting);
        assert!(State::Failed(0) > State::Restarting && State::Restarting > State::Running);
        let (_, ports) = read(
            "running\tUp 2 minutes (healthy)\t6380/tcp, 0.0.0.0:5683->5683/udp, \
             [::]:5683->5683/udp, 127.0.0.1:32768->6379/tcp",
        );
        assert_eq!(ports, ["0.0.0.0:5683→5683/udp", "127.0.0.1:32768→6379"]);
    }

    #[test]
    #[ignore = "needs Docker"]
    fn services_run_until_they_change_or_stop() {
        use std::sync::mpsc;
        let dir = std::env::temp_dir().join(format!("proton_services_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let run = |script: &str| {
            let image = crate::docker_pg::IMAGE;
            serde_json::json!({ "image": image, "init": true, "entrypoint": ["sh", "-c", script] })
        };
        let (tx, rx) = mpsc::channel();
        let tell: Tell = Arc::new(move |e| {
            let _ = tx.send(e);
        });
        let until = |wanted: &[(&str, State)]| loop {
            match rx.recv_timeout(Duration::from_secs(60)).unwrap() {
                Event::Services(all) => {
                    let now: Vec<_> = all.iter().map(|c| (c.name.as_str(), c.state)).collect();
                    if now == wanted {
                        break;
                    }
                }
                Event::NoServices(why) => panic!("{why}"),
                _ => {}
            }
        };
        let there = || {
            let of = format!("name={}-", Service::new(&dir, STACK).stack());
            stack::docker(&["ps", "-aq", "--filter", &of]).unwrap()
        };
        let mut services = Services::new(&dir);
        let one =
            serde_json::json!({ "services": { "bad": run("exit 3"), "up": run("sleep 60") } });
        services.follow(Some(&one), &[], &tell);
        until(&[("bad", State::Failed(3)), ("up", State::Running)]);
        let was = there();
        services.follow(Some(&one), &[], &tell);
        assert_eq!(there(), was, "nothing changed");
        let other = serde_json::json!({ "services": { "well": run("true") } });
        services.follow(Some(&other), &[], &tell);
        until(&[("well", State::Done)]);
        services.follow(None, &[], &tell);
        until(&[]);
        assert_eq!(there(), "");
        stack::tidy(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

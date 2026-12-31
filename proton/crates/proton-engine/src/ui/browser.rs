//! Chrome, without a window, over its debugging pipe: one private session per
//! person, what a page shows, and what went wrong on it.

use super::tab::{thrown, Tab};
use anyhow::{anyhow, bail, Context as _, Result};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const NAMES: [&str; 7] = [
    "google-chrome-stable",
    "google-chrome",
    "chromium",
    "chromium-browser",
    "microsoft-edge-stable",
    "microsoft-edge",
    "brave",
];
/// How old a profile is that no browser uses any more.
const LEFT: Duration = Duration::from_secs(24 * 60 * 60);
const MAC: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

/// `PROTON_BROWSER`, else the first Chrome or a relative of it installed.
fn find() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("PROTON_BROWSER") {
        return Ok(p.into());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    NAMES
        .iter()
        .flat_map(|n| folders.iter().map(move |f| f.join(n)))
        .chain([PathBuf::from(MAC)])
        .find(|p| p.is_file())
        .context("no Chrome, Chromium or Edge found to open the UI in: install one, or set PROTON_BROWSER to its program")
}

pub struct Browser {
    child: Child,
    to: Option<ChildStdin>,
    from: Receiver<Value>,
    next: u64,
    events: VecDeque<Value>,
    profile: PathBuf,
}

impl Browser {
    /// Start it with a profile of its own in `folder`, which it removes.
    pub fn start(folder: &Path) -> Result<Self> {
        static STARTED: AtomicUsize = AtomicUsize::new(0);
        let program = find()?;
        // Others may run now; one of long ago was stopped before it could
        // take its own away.
        for old in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let since = old.metadata().and_then(|m| m.modified());
            if since.is_ok_and(|t| t.elapsed().is_ok_and(|e| e > LEFT)) {
                let _ = std::fs::remove_dir_all(old.path());
            }
        }
        let nth = STARTED.fetch_add(1, Ordering::Relaxed);
        let profile = folder.join(format!("{}-{nth}", std::process::id()));
        std::fs::create_dir_all(&profile)?;
        // It reads commands on 3 and answers on 4, and ends when 3 closes.
        let mut child = Command::new("/bin/sh")
            .args(["-c", "exec \"$@\" 3<&0 4>&1 </dev/null >/dev/null", "sh"])
            .arg(&program)
            .args([
                "--headless=new",
                "--remote-debugging-pipe",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-networking",
                "--disable-sync",
                "--disable-extensions",
                "--hide-scrollbars",
            ])
            .arg(format!("--user-data-dir={}", profile.display()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("starting {}", program.display()))?;
        let to = child.stdin.take();
        let out = child.stdout.take().context("the browser's answers")?;
        let (tx, from) = mpsc::channel();
        std::thread::spawn(move || {
            for m in BufReader::new(out).split(0).map_while(Result::ok) {
                let Ok(v) = serde_json::from_slice(&m) else {
                    continue;
                };
                if tx.send(v).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            to,
            from,
            next: 0,
            events: VecDeque::new(),
            profile,
        })
    }

    fn call(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<Value> {
        self.next += 1;
        let id = self.next;
        let mut m = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            m["sessionId"] = json!(s);
        }
        let to = self.to.as_mut().context("the browser is closed")?;
        to.write_all(format!("{m}\0").as_bytes())?;
        to.flush()?;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let v = self
                .from
                .recv_timeout(left)
                .map_err(|_| anyhow!("the browser did not answer {method}"))?;
            if v["id"] == json!(id) {
                if let Some(e) = v["error"]["message"].as_str() {
                    bail!("the browser refused {method}: {e}");
                }
                return Ok(v["result"].clone());
            }
            self.events.push_back(v);
        }
    }

    pub fn tab(&mut self) -> Result<Tab> {
        let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
        let c = self.call(None, "Target.createBrowserContext", json!({}))?;
        let context = text(&c, "browserContextId");
        let t = self.call(
            None,
            "Target.createTarget",
            json!({ "url": "about:blank", "browserContextId": context }),
        )?;
        let target = text(&t, "targetId");
        let s = self.call(
            None,
            "Target.attachToTarget",
            json!({ "targetId": target, "flatten": true }),
        )?;
        let session = text(&s, "sessionId");
        for domain in ["Page", "Runtime", "Network", "Log"] {
            self.call(Some(&session), &format!("{domain}.enable"), json!({}))?;
        }
        Ok(Tab {
            session,
            target,
            context,
            loading: HashSet::new(),
            quiet: Instant::now(),
            wrong: Vec::new(),
        })
    }

    pub fn close(&mut self, t: Tab) {
        let _ = self.call(None, "Target.closeTarget", json!({ "targetId": t.target }));
        let context = json!({ "browserContextId": t.context });
        let _ = self.call(None, "Target.disposeBrowserContext", context);
    }

    pub fn size(&mut self, t: &Tab, [width, height]: [u32; 2], phone: bool) -> Result<()> {
        let size =
            json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": phone });
        self.call(Some(&t.session), "Emulation.setDeviceMetricsOverride", size)?;
        Ok(())
    }

    /// Go to `url`, forgetting what went wrong before.
    pub fn open(&mut self, t: &mut Tab, url: &str) -> Result<()> {
        self.listen(t, Duration::ZERO);
        t.wrong.clear();
        t.loading.clear();
        t.quiet = Instant::now();
        let a = self.call(Some(&t.session), "Page.navigate", json!({ "url": url }))?;
        if let Some(e) = a["errorText"].as_str().filter(|e| !e.is_empty()) {
            bail!("{url} does not open: {e}");
        }
        Ok(())
    }

    /// The value of some JavaScript on the page.
    pub fn eval(&mut self, t: &Tab, script: &str) -> Result<Value> {
        let ask = json!({ "expression": script, "returnByValue": true, "awaitPromise": true });
        let a = self.call(Some(&t.session), "Runtime.evaluate", ask)?;
        if a.get("exceptionDetails").is_some() {
            bail!("a script failed on the page: {}", thrown(&a));
        }
        Ok(a["result"]["value"].clone())
    }

    /// Type into what has the focus, as a person does.
    pub fn write(&mut self, t: &Tab, text: &str) -> Result<()> {
        self.call(
            Some(&t.session),
            "Input.insertText",
            json!({ "text": text }),
        )?;
        Ok(())
    }

    /// Wait until nothing loads and `script` gives something, or `within` has
    /// passed: then null.
    pub fn until(&mut self, t: &mut Tab, script: &str, within: Duration) -> Result<Value> {
        let deadline = Instant::now() + within;
        loop {
            self.listen(t, Duration::from_millis(100));
            let late = Instant::now() > deadline;
            let quiet = t.loading.is_empty() && t.quiet.elapsed() > Duration::from_millis(400);
            if !quiet && !late {
                continue;
            }
            // A page that is being left has no answer yet.
            match self.eval(t, script) {
                Ok(v) if !v.is_null() => return Ok(v),
                Err(e) if late => return Err(e),
                Ok(_) if late => return Ok(Value::Null),
                _ => {}
            }
        }
    }

    /// The names of the cookies the tab's person has for `url`.
    pub fn cookies(&mut self, t: &Tab, url: &str) -> Result<Vec<String>> {
        let ask = json!({ "urls": [url] });
        let a = self.call(Some(&t.session), "Network.getCookies", ask)?;
        let all = a["cookies"].as_array().into_iter().flatten();
        Ok(all
            .filter_map(|c| Some(c["name"].as_str()?.to_string()))
            .collect())
    }

    /// Take one away, as when it has run out.
    pub fn forget(&mut self, t: &Tab, url: &str, cookie: &str) -> Result<()> {
        let which = json!({ "name": cookie, "url": url });
        self.call(Some(&t.session), "Network.deleteCookies", which)?;
        Ok(())
    }

    pub fn picture(&mut self, t: &Tab, file: &Path) -> Result<()> {
        let a = self.call(Some(&t.session), "Page.captureScreenshot", json!({}))?;
        let data = a["data"].as_str().context("no picture")?;
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD.decode(data)?;
        std::fs::write(file, bytes).with_context(|| format!("writing {}", file.display()))
    }

    /// Take in what happened on the tab, for at least `time`.
    fn listen(&mut self, t: &mut Tab, time: Duration) {
        let deadline = Instant::now() + time;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.from.recv_timeout(left) {
                Ok(v) => self.events.push_back(v),
                Err(_) => break,
            }
        }
        for e in std::mem::take(&mut self.events) {
            if e["sessionId"] == json!(t.session) {
                t.hear(&e["method"], &e["params"]);
            }
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        // Its end of the pipe closing ends it, with its helpers.
        self.to = None;
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}

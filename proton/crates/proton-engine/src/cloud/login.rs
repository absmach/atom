//! Signing in to a cloud in the browser, and the tokens that come of it: OAuth
//! with PKCE, answered to a port of this machine (RFC 8252).

use super::http::{self, Body};
use crate::studio::recent;
use anyhow::{bail, ensure, Context as _, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use std::fs;
use std::io::{ErrorKind, Read as _, Write as _};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long somebody has to sign in.
const WITHIN: Duration = Duration::from_secs(600);

/// What a cloud says of itself.
#[derive(Deserialize)]
struct Cloud {
    issuer: String,
    client_id: String,
    url: String,
    scopes: String,
}

/// Who is signed in, as it is kept on this machine.
#[derive(Clone, Serialize, Deserialize)]
pub struct Kept {
    pub url: String,
    /// What people call them there.
    #[serde(default)]
    pub name: String,
    issuer: String,
    client_id: String,
    access: String,
    refresh: String,
    /// When the access token ends, in seconds since 1970.
    until: u64,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_secs()
}

fn random() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// A sign-in that waits for the person.
pub struct Login {
    /// The page to open in a browser.
    pub address: String,
    cloud: Cloud,
    here: TcpListener,
    back: String,
    verifier: String,
    state: String,
}

impl Login {
    pub fn begin(url: &str) -> Result<Self> {
        let url = url.trim().trim_end_matches('/');
        let (status, said) = http::ask(
            "GET",
            &format!("{url}/.well-known/atom-cloud"),
            None,
            Body::None,
        )
        .with_context(|| format!("signing in to {url}"))?;
        ensure!(
            status == 200,
            "{url} is no Atom Cloud: it answered {status}"
        );
        let mut cloud: Cloud =
            serde_json::from_value(said).with_context(|| format!("{url} is no Atom Cloud"))?;
        for of in [&mut cloud.url, &mut cloud.issuer] {
            *of = of.trim_end_matches('/').to_string();
            http::safe(of)?;
        }
        let here = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let back = format!("http://127.0.0.1:{}/callback", here.local_addr()?.port());
        let (verifier, state) = (random()?, random()?);
        let ask = http::form(&[
            ("response_type", "code"),
            ("client_id", &cloud.client_id),
            ("redirect_uri", &back),
            ("scope", &cloud.scopes),
            ("state", &state),
            (
                "code_challenge",
                &URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
            ),
            ("code_challenge_method", "S256"),
        ]);
        Ok(Self {
            address: format!("{}/oauth/authorize?{ask}", cloud.issuer),
            cloud,
            here,
            back,
            verifier,
            state,
        })
    }

    /// Wait until the person has signed in and said yes, or `stop`.
    pub fn wait(self, stop: &AtomicBool) -> Result<Kept> {
        self.here.set_nonblocking(true)?;
        let end = Instant::now() + WITHIN;
        while Instant::now() < end && !stop.load(Ordering::Relaxed) {
            match self.here.accept() {
                Ok((mut stream, _)) => {
                    if let Some(done) = self.hear(&mut stream) {
                        return done;
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => return Err(e.into()),
            }
        }
        bail!("nobody signed in: run it again")
    }

    /// One request to our port; none when it is not the answer waited for.
    fn hear(&self, stream: &mut TcpStream) -> Option<Result<Kept>> {
        let asked = asked(stream).unwrap_or_default();
        let answer = match answered(&asked, &self.state, &self.cloud.issuer) {
            Some(answer) => answer,
            None => {
                reply(stream, "404 Not Found", None, "Nothing is here.");
                return None;
            }
        };
        let done = answer.and_then(|code| self.exchange(&code));
        match &done {
            Ok(kept) => {
                let to = format!("{}/connected", kept.url);
                reply(stream, "303 See Other", Some(&to), "You are signed in.");
            }
            Err(e) => reply(stream, "400 Bad Request", None, &format!("{e:#}")),
        }
        Some(done)
    }

    fn exchange(&self, code: &str) -> Result<Kept> {
        let cloud = &self.cloud;
        let got = tokens(
            &cloud.issuer,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &cloud.client_id),
                ("redirect_uri", &self.back),
                ("code_verifier", &self.verifier),
                ("code", code),
            ],
        )?
        .map_err(|why| anyhow::anyhow!("{why}"))?;
        let mut kept = Kept {
            url: cloud.url.clone(),
            name: String::new(),
            issuer: cloud.issuer.clone(),
            client_id: cloud.client_id.clone(),
            access: got.access_token,
            refresh: got
                .refresh_token
                .context("the cloud gave no refresh token")?,
            until: now() + got.expires_in,
        };
        let me = http::ask(
            "GET",
            &format!("{}/api/me", kept.url),
            Some(&kept.access),
            Body::None,
        );
        if let Ok((200, me)) = me {
            kept.name = me["name"].as_str().unwrap_or_default().into();
        }
        let _lock = lock()?;
        keep(&kept)?;
        Ok(kept)
    }
}

/// The path that a browser asks our port for.
fn asked(stream: &mut TcpStream) -> Result<String> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut head = Vec::new();
    let mut some = [0; 4096];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 64 << 10 {
        match stream.read(&mut some)? {
            0 => break,
            n => head.extend_from_slice(&some[..n]),
        }
    }
    let head = String::from_utf8_lossy(&head);
    let path = head.strip_prefix("GET ").and_then(|h| h.split(' ').next());
    Ok(path.unwrap_or_default().to_string())
}

fn reply(stream: &mut TcpStream, status: &str, to: Option<&str>, text: &str) {
    let to = to.map(|t| format!("Location: {t}\r\n")).unwrap_or_default();
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{to}Content-Type: text/plain; charset=utf-8\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n\
         Connection: close\r\nContent-Length: {}\r\n\r\n{text}",
        text.len()
    );
}

/// The code in the address the person came back to, or why there is none. An
/// address without our `state` is not the cloud's answer.
fn answered(path: &str, state: &str, issuer: &str) -> Option<Result<String>> {
    let query = path.strip_prefix("/callback?")?;
    let get = |name: &str| {
        let pairs = query.split('&').filter_map(|p| p.split_once('='));
        pairs.filter(|p| p.0 == name).map(|p| plain(p.1)).next()
    };
    if get("state")? != state || get("iss").is_some_and(|iss| iss != issuer) {
        return None;
    }
    Some(match (get("code"), get("error")) {
        (Some(code), None) => Ok(code),
        (_, Some(e)) if e == "access_denied" => Err(anyhow::anyhow!("you said no in the browser")),
        (_, why) => Err(anyhow::anyhow!(
            "the cloud refused: {}",
            get("error_description").or(why).unwrap_or_default()
        )),
    })
}

/// A value of a query as it was before it was escaped.
fn plain(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        let hex = bytes.get(at + 1..at + 3).filter(|_| bytes[at] == b'%');
        let byte = hex.and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match byte {
            Some(b) => {
                out.push(b);
                at += 3;
            }
            None => {
                out.push(if bytes[at] == b'+' { b' ' } else { bytes[at] });
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// New tokens, or why Atom gives none.
fn tokens(issuer: &str, form: &[(&str, &str)]) -> Result<Result<Tokens, String>> {
    let url = format!("{issuer}/oauth/token");
    let (status, said) = http::ask("POST", &url, None, Body::Form(form))?;
    match status {
        200 => Ok(Ok(serde_json::from_value(said).context("no tokens")?)),
        // Only this says that the sign-in itself is over.
        400 | 401 => Ok(Err(http::why(status, &said, issuer))),
        _ => bail!("{}", http::why(status, &said, issuer)),
    }
}

// ─── What is kept ────────────────────────────────────────────────────────────

const FILE: &str = "cloud.json";

/// Who is signed in, if somebody is.
pub fn kept() -> Option<Kept> {
    let text = fs::read_to_string(recent::setting(FILE)?).ok()?;
    serde_json::from_str(&text).ok()
}

/// A refresh token works once: one program at a time uses it.
fn lock() -> Result<fs::File> {
    let at = recent::setting("cloud.lock").context("HOME is not set")?;
    fs::create_dir_all(at.parent().context("a folder")?)?;
    let file = fs::File::create(at)?;
    file.lock()?;
    Ok(file)
}

fn keep(kept: &Kept) -> Result<()> {
    let at = recent::setting(FILE).context("HOME is not set")?;
    secret(&at, &serde_json::to_string_pretty(kept)?)
        .with_context(|| format!("writing {}", at.display()))
}

/// Write a file that only its owner reads, whole or not at all.
fn secret(at: &Path, text: &str) -> std::io::Result<()> {
    let new = at.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&new)?.write_all(text.as_bytes())?;
    fs::rename(new, at)
}

/// The cloud, and a token for it that works for some minutes more.
pub fn token() -> Result<(String, String)> {
    const NOBODY: &str =
        "you are not signed in to Atom Cloud: run `atom login`, or sign in in Studio";
    let _lock = lock()?;
    let mut kept = kept().context(NOBODY)?;
    if kept.until < now() + 300 {
        let got = tokens(
            &kept.issuer,
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &kept.client_id),
                ("refresh_token", &kept.refresh),
            ],
        )?;
        let Ok(got) = got else {
            forget();
            bail!("your sign-in to {} ended: run `atom login` again", kept.url);
        };
        kept.access = got.access_token;
        kept.refresh = got.refresh_token.unwrap_or(kept.refresh);
        kept.until = now() + got.expires_in;
        keep(&kept)?;
    }
    Ok((kept.url, kept.access))
}

fn forget() {
    if let Some(at) = recent::setting(FILE) {
        let _ = fs::remove_file(at);
    }
}

/// End the sign-in, here and in the cloud. The cloud's address, if somebody
/// was signed in; and whether the cloud heard of it.
pub fn logout() -> Result<Option<(String, bool)>> {
    let _lock = lock()?;
    let Some(kept) = kept() else { return Ok(None) };
    let form = [
        ("client_id", kept.client_id.as_str()),
        ("token", kept.refresh.as_str()),
    ];
    let url = format!("{}/oauth/revoke", kept.issuer);
    let told: Result<(u16, Value)> = http::ask("POST", &url, None, Body::Form(&form));
    forget();
    Ok(Some((kept.url, matches!(told, Ok((200, _))))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_clouds_answer_ends_the_wait() {
        let said = |path: &str| answered(path, "s1", "http://localhost:9000/atom");
        let iss = "iss=http%3A%2F%2Flocalhost%3A9000%2Fatom";
        let code = said(&format!("/callback?code=a%2Bb&state=s1&{iss}"));
        assert_eq!(code.unwrap().unwrap(), "a+b");
        for other in [
            "/favicon.ico",
            "/callback?code=a",
            "/callback?code=a&state=s2",
            "/callback?code=a&state=s1&iss=https%3A%2F%2Fevil.example",
        ] {
            assert!(said(other).is_none(), "{other}");
        }
        let no = said("/callback?error=access_denied&state=s1").unwrap();
        assert!(no.unwrap_err().to_string().contains("you said no"));
        let why = said("/callback?error=x&error_description=not+now&state=s1").unwrap();
        assert!(why.unwrap_err().to_string().contains("not now"));
    }

    #[cfg(unix)]
    #[test]
    fn tokens_are_for_their_owner_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let at = std::env::temp_dir().join(format!("proton-cloud-{}.json", std::process::id()));
        for text in ["one", "two"] {
            secret(&at, text).unwrap();
            assert_eq!(fs::read_to_string(&at).unwrap(), text);
            assert_eq!(
                fs::metadata(&at).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::remove_file(at).unwrap();
    }
}

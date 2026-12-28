//! What changed in who may do what since a person last agreed to it, whoever
//! changed it: an agent in Studio's terminal, one without a window, or a
//! person by hand.
//!
//! What they agreed to is a copy of the files it is made of. It guards against
//! mistakes, not against an agent that means harm: agents run as the person,
//! and could change the copy.

use crate::agent::{held, Held};
use crate::kept::Stale;
use crate::operations::{self, Code};
use anyhow::{bail, Context as _, Result};
use proton_core::project::{self, Project};
use serde::Serialize;
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Beside the turns of agents, and out of git like them.
pub const ACCEPTED: &str = ".proton/accepted";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Files(BTreeMap<String, Vec<u8>>);

impl Files {
    /// The files of a project that say who may do what, and those that check
    /// it.
    pub(crate) fn of(dir: &Path) -> Result<Self> {
        let mut names = vec![
            "proton.toml".into(),
            "access.props.cedar".into(),
            "access.tests.toml".into(),
        ];
        names.extend(project::read_sources(dir)?.into_iter().map(|s| s.name));
        // The rules can leave to an operation what they allow only inside it.
        names.extend(operations::scripts(dir).into_iter().map(|(name, _)| name));
        // Tests can stand on the seeds.
        for seed in fs::read_dir(dir.join("seeds")).into_iter().flatten() {
            let name = seed?.file_name().to_string_lossy().into_owned();
            if name.ends_with(".toml") {
                names.push(format!("seeds/{name}"));
            }
        }
        let mut all = BTreeMap::new();
        for name in names {
            match fs::read(dir.join(&name)) {
                Ok(text) => all.insert(name, text),
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(e).with_context(|| format!("reading {name}")),
            };
        }
        Ok(Self(all))
    }

    pub(crate) fn id(&self) -> String {
        let mut of = Sha256::new();
        for (name, text) in &self.0 {
            for part in [name.as_bytes(), text] {
                of.update((part.len() as u64).to_le_bytes());
                of.update(part);
            }
        }
        format!("{:x}", of.finalize())
    }

    fn write(&self, to: &Path) -> Result<()> {
        for (name, text) in &self.0 {
            let path = to.join(name);
            fs::create_dir_all(path.parent().context("no folder")?)?;
            fs::write(path, text)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Review {
    /// The files that were compared: what [`accept`] is given back.
    pub id: String,
    /// When a person last agreed, in seconds since 1970.
    pub since: Option<u64>,
    pub held: Vec<Held>,
}

/// The project as its files say, and those files: none of them changed while
/// it was read.
fn steady(dir: &Path) -> Result<(Files, Project)> {
    let mut files = Files::of(dir)?;
    for _ in 0..5 {
        let project = project::load(dir)?;
        let now = Files::of(dir)?;
        if now == files {
            return Ok((files, project));
        }
        files = now;
    }
    bail!("the project keeps changing while it is read: try again")
}

/// What a person has to agree to; `None` when they never agreed to anything.
pub fn review(dir: &Path) -> Result<Option<Review>> {
    let at = dir.join(ACCEPTED);
    let Ok(meta) = fs::metadata(&at) else {
        return Ok(None);
    };
    let since = (meta.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|t| t.as_secs());
    let (was, now) = (Files::of(&at)?, Files::of(dir)?);
    let (id, held) = if was == now {
        (now.id(), Vec::new())
    } else {
        let (now, project) = steady(dir)?;
        let before = project::load(&at)?;
        let mut all = held(&before, &Code::of(&before), &project);
        // It compiled when it was accepted: Proton has changed since.
        if !before.diagnostics.is_empty() {
            all.push(Held::said(
                "whether access widened is not known: this version of Proton does not read what \
                 was accepted",
            ));
        }
        (now.id(), all)
    };
    Ok(Some(Review { id, since, held }))
}

/// Tells one answer of [`review`] from another, without working it out.
#[derive(PartialEq, Eq, Hash)]
pub struct Version {
    /// `None` when nobody agreed to anything yet.
    pub accepted: Option<String>,
    pub now: String,
}

pub fn version(dir: &Path) -> Result<Version> {
    let at = dir.join(ACCEPTED);
    Ok(Version {
        accepted: (at.is_dir().then(|| Files::of(&at)).transpose()?).map(|f| f.id()),
        now: Files::of(dir)?.id(),
    })
}

/// A person agrees to the project as it is, or to what a [`Review`] with this
/// `id` showed: [`Stale`] when the files changed since.
pub fn accept(dir: &Path, id: Option<&str>) -> Result<()> {
    let (files, project) = steady(dir)?;
    if id.is_some_and(|id| id != files.id()) {
        return Err(Stale("the project changed since it was reviewed: look again".into()).into());
    }
    if let Some(d) = project.diagnostics.first() {
        bail!("the project does not compile: {}", d.message);
    }
    // Whole or not at all: beside it first, then in its place.
    let at = dir.join(ACCEPTED);
    let part = at.with_extension(format!("{}.part", std::process::id()));
    let gone = |path: &Path| match fs::remove_dir_all(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    gone(&part)?;
    files.write(&part)?;
    // Seeds may hold what is nobody else's, and so do their copies.
    fs::write(part.join(".gitignore"), "*\n")?;
    gone(&at)?;
    fs::rename(&part, &at).with_context(|| format!("writing {ACCEPTED}"))
}

/// A person agrees to `agreed`, in the words of [`Held::text`]. What else is
/// new in who may do what is given back, and then nothing is accepted yet.
pub fn accept_only(dir: &Path, agreed: &[String]) -> Result<Vec<String>> {
    let Some(now) = review(dir)? else {
        accept(dir, None)?;
        return Ok(Vec::new());
    };
    let texts = now.held.into_iter().map(|h| h.text);
    let more: Vec<String> = texts.filter(|t| !agreed.contains(t)).collect();
    if more.is_empty() {
        accept(dir, Some(&now.id))?;
    }
    Ok(more)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wider_access_waits_until_a_person_accepts_it() {
        let dir = std::env::temp_dir().join(format!("proton-review-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("schema")).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
        write(
            "schema/app.cedarschema",
            "entity Shop {};\nentity Item in [Shop] { shop: Shop, listed: Bool, shared: Bool };\n",
        );
        let rule = |when: &str| {
            let rule = "permit (principal, action == Action::\"read\", resource is Item)";
            write("schema/access.cedar", &format!("{rule} when {{ {when} }};"));
        };
        rule("resource.listed");
        assert!(review(&dir).unwrap().is_none(), "nobody agreed yet");
        accept(&dir, None).unwrap();
        let held = || review(&dir).unwrap().unwrap().held;
        assert!(held().is_empty());

        rule("resource.listed || resource.shared");
        let seen = review(&dir).unwrap().unwrap();
        assert_eq!(seen.held.len(), 1, "{:?}", seen.held);
        assert!(seen.held[0].text.contains("access to Item widened"));
        let finding = seen.held[0].finding.as_ref().unwrap();
        assert!(finding.counterexample.is_some(), "with an example");

        // Wider still, before the person said yes to what they saw.
        rule("true");
        let late = accept(&dir, Some(&seen.id)).unwrap_err();
        assert!(late.downcast_ref::<Stale>().is_some(), "{late}");
        assert!(!held().is_empty());

        let seen = review(&dir).unwrap().unwrap();
        accept(&dir, Some(&seen.id)).unwrap();
        assert!(held().is_empty());

        // From narrow back to what was accepted is nothing new.
        rule("resource.listed");
        assert!(held().is_empty());
        rule("true");
        assert!(held().is_empty());

        // What does not compile is not agreed to.
        rule("resource.nothing");
        assert!(held()[0].text.contains("no longer compile"));
        assert!(accept(&dir, None).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}

//! What an app's UI begins as: a small React app that shows every planned
//! screen as it is. Whoever builds the UI replaces its screens one by one.

use super::looks::FONTS;
use super::settings::Settings;
use super::theme;
use anyhow::{Context as _, Result};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Its files, by their place in `ui/`.
macro_rules! files {
    ($($name:literal),* $(,)?) => { &[$(($name, include_str!($name))),*] };
}
const FILES: &[(&str, &str)] = files![
    "index.html",
    "package.json",
    "package-lock.json",
    "tsconfig.json",
    "vite.config.ts",
    "src/address.tsx",
    "src/api.ts",
    "src/app.tsx",
    "src/general/actions.tsx",
    "src/general/detail.tsx",
    "src/general/form.tsx",
    "src/general/index.tsx",
    "src/general/list.tsx",
    "src/general/parts.tsx",
    "src/general/sharing.tsx",
    "src/kit.tsx",
    "src/main.tsx",
    "src/own.ts",
    "src/plan.ts",
    "src/values.tsx",
];
const THEME: (&str, &str) = ("src/theme.css", include_str!("src/theme.css"));

/// The values of the theme that the person chose already.
fn chosen(s: &Settings) -> BTreeMap<String, String> {
    let font = FONTS.iter().find(|f| f.label == s.font);
    let font = font.map_or("", |f| f.stack.as_str());
    let of = [&s.color, &s.accent, &s.background, &s.text];
    let colors = of.map(String::as_str);
    [
        "--look-primary",
        "--look-accent",
        "--look-background",
        "--look-text",
    ]
    .into_iter()
    .zip(colors)
    .chain([("--look-heading", font), ("--look-body", font)])
    .filter(|(_, v)| !v.is_empty())
    .map(|(name, v)| (name.into(), v.into()))
    .collect()
}

/// Copy it into `ui/`, in the look the settings have, and give them the
/// commands that run it.
pub fn write(dir: &Path, settings: &mut Settings) -> Result<()> {
    let look = theme::with(THEME.1, &chosen(settings))?;
    let files = FILES.iter().copied().chain([(THEME.0, look.as_str())]);
    for (name, text) in files {
        let file = dir.join("ui").join(name);
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(&file, text).with_context(|| format!("writing {}", file.display()))?;
    }
    settings.install = "npm install".into();
    settings.dev = "npm run dev -- --port $PORT --strictPort".into();
    settings.check = "npm run check".into();
    settings.build = "npm run build".into();
    settings.save(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// `npm install` takes what the lockfile says only where the two agree.
    /// To write it again: `npm install --package-lock-only` beside them.
    #[test]
    fn the_lockfile_is_of_the_packages_it_is_beside() {
        let read = |name: &str| -> Value {
            let (_, text) = FILES.iter().find(|(n, _)| *n == name).unwrap();
            serde_json::from_str(text).unwrap()
        };
        let (package, lock) = (read("package.json"), read("package-lock.json"));
        let packages = lock["packages"].as_object().unwrap();
        for of in ["dependencies", "devDependencies"] {
            assert_eq!(packages[""][of], package[of], "{of}");
        }
        for (name, one) in packages {
            // The project itself, and what comes inside another package.
            if name.is_empty() || one["inBundle"] == true {
                continue;
            }
            let from = one["resolved"].as_str().unwrap_or_default();
            assert!(from.starts_with("https://registry.npmjs.org/"), "{name}");
            assert!(one["integrity"].is_string(), "{name}");
        }
    }
}

//! The theme of the app's UI: the variables its stylesheet gives the whole
//! page. A person changes their values in Studio, here in the file, and the
//! rest of it stays as it is written.

use super::edit::{self, Change};
use super::settings::Settings;
use super::test::made_by_tools;
use anyhow::{ensure, Context as _, Result};
use proton_harness::snapshot::Snapshot;
use serde::Serialize;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

/// The main values by the names they have in every app's theme, and what each
/// is for: palettes and fonts are changed by these.
pub const MAIN: [(&str, &str); 7] = [
    ("--look-primary", "what people act on"),
    ("--look-accent", "the accent, used sparingly"),
    ("--look-background", "the page"),
    ("--look-text", "text"),
    ("--look-radius", "corners"),
    ("--look-heading", "the font of headings"),
    ("--look-body", "the font of the rest"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Colour,
    Length,
    Font,
    /// Worked out from others, or nothing to pick a value for.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Theme {
    /// Under the project; none when no stylesheet has a variable.
    pub file: Option<String>,
    pub variables: Vec<Variable>,
}

/// Past what is quoted or in brackets, or a comment, that begins at `i`;
/// `None` when nothing of the kind does.
fn past(css: &str, i: usize) -> Option<usize> {
    let rest = &css[i..];
    if rest.starts_with("/*") {
        return Some(rest.find("*/").map_or(css.len(), |n| i + n + 2));
    }
    let open = rest.chars().next()?;
    // An address needs no quotes, and may have any sign but its end.
    let bare = open == '(' && css[..i].to_ascii_lowercase().ends_with("url") && {
        let within = rest[1..].trim_start();
        !within.starts_with(['"', '\''])
    };
    if !matches!(open, '"' | '\'' | '(') {
        return None;
    }
    let mut at = i + 1;
    while let Some(c) = css[at..].chars().next() {
        match c {
            '\\' => at += 1 + css[at + 1..].chars().next().map_or(0, char::len_utf8),
            ')' if open == '(' => return Some(at + 1),
            _ if c == open && open != '(' => return Some(at + 1),
            _ if open == '(' && !bare => at = past(css, at).unwrap_or(at + c.len_utf8()),
            _ => at += c.len_utf8(),
        }
    }
    Some(css.len())
}

/// Whether what stands before a `{` opens the values of the whole page.
fn whole_page(before: &str) -> bool {
    before.starts_with("@theme")
        || (before.split(',')).any(|s| matches!(s.trim(), ":root" | "html" | ":host"))
}

/// Each variable that `css` gives the whole page, and where its value is.
/// What only holds at times, as on small screens or in the dark, is left out.
fn variables(css: &str) -> Vec<(String, Range<usize>)> {
    /// What a block is to its variables.
    #[derive(Clone, Copy, PartialEq)]
    enum Block {
        Layer,
        Page,
        Other,
    }
    let mut out = Vec::new();
    let mut blocks: Vec<Block> = Vec::new();
    // Where the statement began, past comments before it.
    let mut from = 0;
    let mut i = 0;
    while let Some(c) = css[i..].chars().next() {
        if let Some(to) = past(css, i) {
            if c == '/' && css[from..i].trim().is_empty() {
                from = to;
            }
            i = to;
            continue;
        }
        if matches!(c, '{' | '}' | ';') {
            let said = &css[from..i];
            if c != '{' && blocks.last() == Some(&Block::Page) {
                if let Some((name, value)) = said.split_once(':') {
                    let name = name.trim();
                    let start = i - value.trim_start().len();
                    if name.starts_with("--") && !value.trim().is_empty() {
                        out.push((name.to_string(), start..start + value.trim().len()));
                    }
                }
            }
            if c == '{' {
                let top = blocks.iter().all(|b| *b == Block::Layer);
                blocks.push(match said.trim() {
                    s if top && s.starts_with("@layer") => Block::Layer,
                    s if top && whole_page(s) => Block::Page,
                    _ => Block::Other,
                });
            } else if c == '}' {
                blocks.pop();
            }
            from = i + 1;
        }
        i += c.len_utf8();
    }
    out
}

fn kind(value: &str) -> Kind {
    const COLOURS: [&str; 9] = [
        "rgb(", "rgba(", "hsl(", "hsla(", "hwb(", "lab(", "lch(", "oklab(", "oklch(",
    ];
    let v = value.trim().to_ascii_lowercase();
    if v.contains("var(") {
        return Kind::Other;
    }
    let hex = v.strip_prefix('#');
    if hex.is_some_and(|h| matches!(h.len(), 3 | 4 | 6 | 8))
        || matches!(v.as_str(), "white" | "black")
        || COLOURS.iter().any(|c| v.starts_with(c)) && v.ends_with(')')
    {
        return Kind::Colour;
    }
    let unit = v.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-'));
    if unit.len() < v.len() && matches!(unit, "px" | "rem" | "em") {
        return Kind::Length;
    }
    let families = ["serif", "sans-serif", "monospace", "system-ui"];
    match (v.split(',')).any(|f| families.contains(&f.trim())) {
        true => Kind::Font,
        false => Kind::Other,
    }
}

/// The stylesheet with most of the variables, under `ui/`, and its text.
fn find(dir: &Path) -> Result<Option<(String, String)>> {
    let ui = dir.join("ui");
    if !ui.is_dir() {
        return Ok(None);
    }
    let files = Snapshot::take(&ui, None)?.0.into_keys();
    let sheets = files.filter(|f| f.ends_with(".css") && !made_by_tools(f));
    let mut most = None;
    for file in sheets {
        let text = std::fs::read_to_string(ui.join(&file)).unwrap_or_default();
        let n = variables(&text).len();
        if n > most.as_ref().map_or(0, |(n, _, _)| *n) {
            most = Some((n, file, text));
        }
    }
    Ok(most.map(|(_, file, text)| (file, text)))
}

/// The values that hold in `css`: of a variable told twice, the last.
fn values(css: &str) -> Vec<Variable> {
    let mut out: Vec<Variable> = Vec::new();
    for (name, at) in variables(css) {
        let value = css[at].to_string();
        let kind = kind(&value);
        let new = Variable { name, value, kind };
        match out.iter_mut().find(|v| v.name == new.name) {
            Some(was) => *was = new,
            None => out.push(new),
        }
    }
    out
}

pub fn load(dir: &Path) -> Result<Theme> {
    Ok(match find(dir)? {
        Some((file, text)) => Theme {
            file: Some(format!("ui/{file}")),
            variables: values(&text),
        },
        None => Theme::default(),
    })
}

/// `css` with the `wanted` values.
fn with(css: &str, wanted: &BTreeMap<String, String>) -> Result<String> {
    let there = variables(css);
    let mut out = css.to_string();
    let mut expected = values(css);
    for (name, value) in wanted {
        let value = value.trim();
        let last = there.iter().rposition(|v| v.0 == *name);
        last.with_context(|| format!("the theme has no {name}"))?;
        ensure!(!value.is_empty(), "{name} needs a value");
        for v in expected.iter_mut().filter(|v| v.name == *name) {
            v.value = value.into();
            v.kind = kind(value);
        }
    }
    // From the end, so that the places before stay true.
    for (i, (name, at)) in there.iter().enumerate().rev() {
        let last = there.iter().rposition(|v| v.0 == *name) == Some(i);
        if let Some(value) = wanted.get(name).filter(|_| last) {
            out.replace_range(at.clone(), value.trim());
        }
    }
    // A value that ends its own statement, or takes in the next, would change
    // more than itself.
    ensure!(
        values(&out) == expected,
        "that is not a value of a variable"
    );
    Ok(out)
}

/// Give variables other values: the file it went to.
pub fn write(dir: &Path, wanted: &BTreeMap<String, String>) -> Result<String> {
    let (file, before) = find(dir)?.context("the UI has no theme")?;
    let after = with(&before, wanted)?;
    let at = format!("{file}:1:0");
    let name = edit::write(dir, &Change { at, before, after })?;
    tell(dir)?;
    Ok(name)
}

/// Have the settings say the main colours as the theme has them now: whoever
/// works on the UI next goes by the settings.
pub fn tell(dir: &Path) -> Result<()> {
    let theme = load(dir)?;
    let was = Settings::load(dir)?;
    let mut now = was.clone();
    for (field, name) in [
        &mut now.color,
        &mut now.accent,
        &mut now.background,
        &mut now.text,
    ]
    .into_iter()
    .zip(MAIN)
    {
        let mut all = theme.variables.iter();
        if let Some(v) = all.find(|v| v.name == name.0 && v.kind == Kind::Colour) {
            field.clone_from(&v.value);
        }
    }
    match now == was {
        true => Ok(()),
        false => now.save(dir),
    }
}

/// The main names, as an agent is told them.
pub fn names() -> String {
    MAIN.map(|(name, what)| format!("`{name}` ({what})"))
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const CSS: &str = r##"/* :root { --no: #000; } */
@import "@fontsource/inter";
@layer base {
  :root, :host { --look-primary: #18181b; --bg:#fff }
}
/* The rest; all { of } it. */
:root {
  color-scheme: light;
  --icon: url("data:image/svg+xml;a,{%3Csvg fill='#111'%3E}"); --bare: url(data:x;y,'z);
  /* Text; quietly. */
  --look-text: rgb(24 24 27 / 0.9); /* after */
  --size: 1.0625rem;
  --look-body: "Inter; Variable", system-ui, sans-serif;
  --hover: color-mix(in srgb, var(--look-primary), white 20%);
}
@theme { --radius-md: 8px; }
@media (max-width: 48rem) { :root { --size: 1rem; } }
.dark, :root[data-theme="dark"] { --look-text: white; }
.card { --size: 2rem; }
"##;

    fn wanted(all: &[(&str, &str)]) -> BTreeMap<String, String> {
        all.iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_theme_is_what_the_whole_page_always_has() {
        let all = values(CSS);
        let of: Vec<_> = (all.iter())
            .map(|v| (v.name.as_str(), v.value.as_str(), v.kind))
            .collect();
        let icon = r##"url("data:image/svg+xml;a,{%3Csvg fill='#111'%3E}")"##;
        assert_eq!(
            of,
            [
                ("--look-primary", "#18181b", Kind::Colour),
                ("--bg", "#fff", Kind::Colour),
                ("--icon", icon, Kind::Other),
                ("--bare", "url(data:x;y,'z)", Kind::Other),
                ("--look-text", "rgb(24 24 27 / 0.9)", Kind::Colour),
                ("--size", "1.0625rem", Kind::Length),
                (
                    "--look-body",
                    "\"Inter; Variable\", system-ui, sans-serif",
                    Kind::Font
                ),
                (
                    "--hover",
                    "color-mix(in srgb, var(--look-primary), white 20%)",
                    Kind::Other
                ),
                ("--radius-md", "8px", Kind::Length),
            ]
        );
        for broken in [
            ":root { --a: \"x",
            ":root { --a: (",
            "/* ",
            "}} :root{",
            "--é: 'ü",
        ] {
            values(broken);
        }
    }

    #[test]
    fn only_the_values_change_and_none_can_say_more() {
        let changed = with(CSS, &wanted(&[("--size", "2px"), ("--bg", " #eee ")])).unwrap();
        let by_hand = CSS
            .replace("--size: 1.0625rem", "--size: 2px")
            .replace("--bg:#fff", "--bg:#eee");
        assert_eq!(changed, by_hand);
        for bad in [
            "",
            "red; --bg: blue",
            "red } body {",
            "red /*",
            "\"red",
            "url(",
            "red;",
        ] {
            assert!(with(CSS, &wanted(&[("--size", bad)])).is_err(), "{bad}");
        }
        assert!(with(CSS, &wanted(&[("--gone", "red")])).is_err());
        // The last one told is the one that holds.
        let twice = ":root{--a:1px}:root{--a:2px}";
        let now = with(twice, &wanted(&[("--a", "3px")])).unwrap();
        assert_eq!(now, ":root{--a:1px}:root{--a:3px}");
    }

    #[test]
    fn a_theme_is_written_undone_and_told_to_the_settings() {
        let dir = std::env::temp_dir().join(format!("proton-theme-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(load(&dir).unwrap(), Theme::default());
        for (file, text) in [
            ("ui/src/theme.css", CSS),
            ("ui/src/one.css", ":root { --look-primary: red; }"),
            ("ui/node_modules/x/x.css", &CSS.repeat(3)),
            ("ui/build/x.css", &CSS.repeat(3)),
        ] {
            let path = dir.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let theme = load(&dir).unwrap();
        assert_eq!(theme.file.as_deref(), Some("ui/src/theme.css"));

        let blue = wanted(&[("--look-primary", "#0000ff")]);
        assert_eq!(write(&dir, &blue).unwrap(), "ui/src/theme.css");
        let told = || Settings::load(&dir).unwrap();
        assert_eq!(told().color, "#0000ff");
        assert_eq!(told().text, "rgb(24 24 27 / 0.9)");
        assert_eq!(told().accent, "", "the theme has none");
        assert_eq!(edit::steps(&dir), (1, 0));
        edit::undo(&dir).unwrap();
        tell(&dir).unwrap();
        assert_eq!(told().color, "#18181b");
        assert_eq!(load(&dir).unwrap(), theme);
        fs::remove_dir_all(&dir).unwrap();
    }
}

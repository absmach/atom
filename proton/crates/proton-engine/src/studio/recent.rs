//! The projects opened lately, kept in `~/.config/proton/studio-recent`,
//! newest first, and where Studio's other settings are.

use std::path::{Path, PathBuf};

const KEPT: usize = 10;

/// Studio's own file `name`, in the user's settings.
pub fn setting(name: &str) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("proton").join(name))
}

/// The projects in `text`, one a line, with `dir` put first when given.
fn with(text: &str, dir: Option<&Path>) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = dir.map(Path::to_path_buf).into_iter().collect();
    for p in text.lines().filter(|l| !l.is_empty()).map(PathBuf::from) {
        if !all.contains(&p) {
            all.push(p);
        }
    }
    all.truncate(KEPT);
    all
}

/// The projects opened lately that are still there.
pub fn recent() -> Vec<PathBuf> {
    let text = setting("studio-recent")
        .and_then(|f| std::fs::read_to_string(f).ok())
        .unwrap_or_default();
    let mut all = with(&text, None);
    all.retain(|p| p.is_dir());
    all
}

/// The project opened last that is still there.
pub fn last() -> Option<PathBuf> {
    recent().into_iter().next()
}

/// Put `dir` first among the recent projects.
pub fn remember(dir: &Path) {
    let Some(file) = setting("studio-recent") else {
        return;
    };
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let lines: Vec<String> = with(&text, Some(dir))
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(file, lines.join("\n") + "\n");
}

/// `webshop · ~/work`: the folder, and where it is.
pub fn label(dir: &Path, home: Option<&Path>) -> String {
    let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy();
    let parent = dir.parent().unwrap_or(dir);
    match home.and_then(|h| parent.strip_prefix(h).ok()) {
        Some(p) if p.as_os_str().is_empty() => format!("{name} · ~"),
        Some(p) => format!("{name} · ~/{}", p.display()),
        None => format!("{name} · {}", parent.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::{label, with, KEPT};
    use std::path::{Path, PathBuf};

    #[test]
    fn a_project_opened_again_moves_to_the_front() {
        let all = with("/a\n/b\n\n/c\n", Some(Path::new("/b")));
        assert_eq!(all, ["/b", "/a", "/c"].map(PathBuf::from));
    }

    #[test]
    fn only_the_latest_are_kept() {
        let text: String = (0..20).map(|i| format!("/p{i}\n")).collect();
        let all = with(&text, Some(Path::new("/new")));
        assert_eq!(all.len(), KEPT);
        assert_eq!(all[0], Path::new("/new"));
    }

    #[test]
    fn a_label_says_where_the_folder_is() {
        let home = Some(Path::new("/home/ana"));
        assert_eq!(
            label(Path::new("/home/ana/work/shop"), home),
            "shop · ~/work"
        );
        assert_eq!(label(Path::new("/home/ana/shop"), home), "shop · ~");
        assert_eq!(label(Path::new("/srv/shop"), home), "shop · /srv");
    }
}

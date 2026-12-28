//! The pages that the UI's code has and its plan does not: an agent or a
//! person may add one without a word in `ui/screens.toml`.

use super::test::SIGN_IN;
use proton_core::screens::Screens;
use regex::Regex;
use std::collections::BTreeMap;
use std::path::Path;

/// A page the code names.
#[derive(Debug, PartialEq, Eq)]
pub struct Page {
    pub id: String,
    pub title: String,
    pub path: String,
    /// The path has a part to fill in, such as a record's id.
    pub takes: bool,
}

/// The pages of the UI in `dir` that `plan` does not have.
pub fn besides(dir: &Path, plan: &Screens) -> Vec<Page> {
    let mut code = Vec::new();
    read(&dir.join("ui/src"), &mut code);
    in_code(&code, plan)
}

/// The text of each file that can have pages in it.
fn read(dir: &Path, code: &mut Vec<String>) {
    let Ok(all) = std::fs::read_dir(dir) else {
        return;
    };
    for e in all.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        // A link may lead anywhere.
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            read(&path, code);
        } else if kind.is_file()
            && !name.contains(".test.")
            && [".tsx", ".jsx", ".vue", ".svelte"]
                .iter()
                .any(|x| name.ends_with(x))
        {
            code.extend(std::fs::read_to_string(&path));
        }
    }
}

fn in_code(code: &[String], plan: &Screens) -> Vec<Page> {
    // `<Route path="/reports">` and `{ path: "/reports" }`; and what a page
    // calls itself: `data-screen="reports"`.
    let route = Regex::new(r#"\bpath\s*[=:]\s*\{?\s*["'`](/?[\w$:\[][\w$:\[\]/.-]*)["'`]"#);
    let screen = Regex::new(r#"\b(?:data-)?screen="([\w-]+)""#);
    let (route, screen) = (route.expect("a pattern"), screen.expect("a pattern"));
    let mut found: BTreeMap<String, Page> = BTreeMap::new();
    let mut add = |path: &str| {
        let path = format!("/{}", path.trim_matches('/'));
        let part = |p: &str| p.starts_with([':', '$', '[']);
        let id = path[1..]
            .split('/')
            .filter(|p| !part(p))
            .collect::<Vec<_>>()
            .join("-");
        let first = path[1..].split('/').next().unwrap_or_default();
        let known = |id: &str| plan.screens.iter().any(|s| s.id == id);
        if id.is_empty() || known(&id) || known(first) || ["none", SIGN_IN, "login"].contains(&&*id)
        {
            return;
        }
        let takes = path[1..].split('/').any(part);
        let title = id.replace(['-', '_'], " ");
        let mut rest = title.chars();
        let first = rest.next().into_iter().flat_map(char::to_uppercase);
        let title: String = first.chain(rest).collect();
        // Its list, where a page has one record's path too.
        let id = if takes { format!("{id}-one") } else { id };
        found.entry(id.clone()).or_insert(Page {
            id,
            title,
            path,
            takes,
        });
    };
    for text in code {
        route.captures_iter(text).for_each(|c| add(&c[1]));
    }
    for text in code {
        screen.captures_iter(text).for_each(|c| add(&c[1]));
    }
    found.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_is_not_planned_is_found() {
        let plan = Screens::parse(
            "[[screen]]\nid = \"orders\"\ntitle = \"Orders\"\nkind = \"list\"\n\
             model = \"Order\"\nroles = [\"clerk\"]\n",
        )
        .unwrap();
        let code = [
            r#"<Route path="/orders" /><Route path="/orders/:id" /><Route path="*" />
               <Route path="/sales-report" element={<Report />} />
               <Route path="/clients/:id" />"#,
            r#"<main data-screen="sign-in" /><Page screen="none" /><main data-screen="orders" />
               <main data-screen="sales-report" /><main data-screen="help" />"#,
        ]
        .map(String::from);
        let found: Vec<_> = in_code(&code, &plan)
            .into_iter()
            .map(|p| (p.title, p.path, p.takes))
            .collect();
        let page = |title: &str, path: &str, takes| (title.to_string(), path.to_string(), takes);
        assert_eq!(
            found,
            [
                page("Clients", "/clients/:id", true),
                page("Help", "/help", false),
                page("Sales report", "/sales-report", false),
            ]
        );
    }

    #[test]
    fn the_plain_ui_has_no_page_besides_the_plan() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui/starter/src");
        let mut code = Vec::new();
        read(&dir, &mut code);
        assert!(code.len() > 5);
        assert_eq!(in_code(&code, &Screens::default()), []);
    }
}

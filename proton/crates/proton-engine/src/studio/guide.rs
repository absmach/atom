//! The product guide: the same Markdown pages as in the Atom documentation
//! site.

use std::sync::LazyLock;

const PAGES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/guide.rs"));

pub struct Page {
    /// `guide/cedar`, as in the site's address.
    pub slug: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    index: String,
}

/// The pages, in reading order.
pub static GUIDE: LazyLock<Vec<Page>> = LazyLock::new(|| {
    PAGES
        .iter()
        .map(|&(slug, source)| {
            let (meta, body) = source.split_once("\n---\n").unwrap_or(("", source));
            let title = meta
                .lines()
                .find_map(|l| l.strip_prefix("title: "))
                .unwrap_or(slug);
            Page {
                slug,
                title,
                body: body.trim(),
                index: format!("{title}\n{body}").to_lowercase(),
            }
        })
        .collect()
});

/// The pages that hold `query`, by their place in [`GUIDE`].
// Require every word, even when one is in the title and another in a code sample.
pub fn matches(query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    let mut hits: Vec<_> = GUIDE
        .iter()
        .enumerate()
        .filter(|(_, page)| {
            query
                .split_whitespace()
                .all(|word| page.index.contains(word))
        })
        .map(|(i, _)| i)
        .collect();
    if !query.trim().is_empty() {
        hits.sort_by_key(|&i| !GUIDE[i].title.to_lowercase().contains(query.trim()));
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::{matches, GUIDE, PAGES};

    #[test]
    fn studio_ships_the_site_guide_in_order() {
        let nav: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../docs/content/docs/guide/meta.json"
        ))
        .unwrap();
        let root: serde_json::Value =
            serde_json::from_str(include_str!("../../../../../docs/content/docs/meta.json"))
                .unwrap();
        let sections: Vec<_> = root["pages"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s.as_str())
            .filter(|s| matches!(*s, "quickstart" | "guide"))
            .collect();
        let mut embedded: Vec<_> = PAGES
            .iter()
            .map(|(slug, _)| slug.split('/').next().unwrap())
            .collect();
        embedded.dedup();
        assert_eq!(embedded, sections);
        assert_eq!(
            PAGES
                .iter()
                .filter(|(slug, _)| *slug == "quickstart")
                .count(),
            1
        );
        let pages: Vec<_> = PAGES
            .iter()
            .filter_map(|(slug, _)| slug.strip_prefix("guide/"))
            .collect();
        assert_eq!(nav["pages"], serde_json::json!(pages));
        for (i, page) in GUIDE.iter().enumerate() {
            assert_ne!(page.title, PAGES[i].0);
            assert!(!page.body.is_empty() && !page.body.starts_with("---"));
        }
    }

    #[test]
    fn search_includes_commands_and_defaults_to_reading_order() {
        assert_eq!(matches("  "), (0..PAGES.len()).collect::<Vec<_>>());
        assert_eq!(
            PAGES[matches("MIGRATIONS  --dialect")[0]].0,
            "guide/migrations"
        );
        assert!(matches("app_list")
            .iter()
            .any(|&i| PAGES[i].0 == "guide/queries"));
        for (term, expected) in [
            ("@on_delete", "guide/annotations"),
            ("no_hidden_read", "guide/checks"),
            ("--caller contactEmail", "guide/walkthrough"),
            ("Cedar rules", "guide/cedar"),
        ] {
            assert_eq!(PAGES[matches(term)[0]].0, expected);
        }
        assert!(matches("unlisted-topic-xyz").is_empty());
    }
}

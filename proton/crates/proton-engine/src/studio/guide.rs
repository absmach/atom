//! The product guide: the same Markdown pages as in the Atom documentation
//! site.

use serde::Serialize;
use std::sync::LazyLock;

/// Each page's slug, the section of the menu it is in, and its source.
const PAGES: &[(&str, &str, &str)] = include!(concat!(env!("OUT_DIR"), "/guide.rs"));

/// Places shown for one page of what a search finds.
const PLACES: usize = 4;

pub struct Page {
    /// `guide/cedar`, as in the site's address.
    pub slug: &'static str,
    pub section: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub body: &'static str,
    parts: Vec<Part>,
}

/// What stands under one heading, up to the next.
struct Part {
    /// None for what comes before the first.
    heading: Option<&'static str>,
    text: &'static str,
    index: String,
}

/// A place in a page that holds the words looked for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Place {
    pub heading: Option<&'static str>,
    /// The line that says it, without its Markdown.
    pub line: String,
}

/// The pages, in reading order.
pub static GUIDE: LazyLock<Vec<Page>> = LazyLock::new(|| {
    PAGES
        .iter()
        .map(|&(slug, section, source)| {
            let (meta, body) = source.split_once("\n---\n").unwrap_or(("", source));
            let said = |key: &str| meta.lines().find_map(|l| l.strip_prefix(key));
            let title = said("title: ").unwrap_or(slug);
            let body = body.trim();
            Page {
                slug,
                section,
                title,
                about: said("description: ").unwrap_or(""),
                body,
                parts: parts(body),
            }
        })
        .collect()
});

fn parts(body: &'static str) -> Vec<Part> {
    let mut starts = vec![(0, None)];
    let (mut at, mut code) = (0, false);
    for line in body.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            code = !code;
        } else if !code && (line.starts_with("## ") || line.starts_with("### ")) {
            starts.push((at, Some(line.trim_start_matches('#').trim())));
        }
        at += line.len();
    }
    let ends = starts.iter().skip(1).map(|s| s.0).chain([body.len()]);
    (starts.iter().zip(ends))
        .map(|(&(from, heading), to)| Part {
            heading,
            text: &body[from..to],
            index: body[from..to].to_lowercase(),
        })
        .collect()
}

/// The pages that hold every word of `query`, by their place in [`GUIDE`],
/// with where they do: first those whose title says it, then a heading, then
/// one part of the page, then the page in all. Every page without a query.
pub fn matches(query: &str) -> Vec<(usize, Vec<Place>)> {
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return (0..GUIDE.len()).map(|i| (i, Vec::new())).collect();
    }
    let all = |text: &str| words.iter().all(|w| text.contains(w));
    let mut hits = Vec::new();
    for (i, page) in GUIDE.iter().enumerate() {
        let title = page.title.to_lowercase();
        let holds =
            |w: &&str| title.contains(*w) || page.parts.iter().any(|p| p.index.contains(*w));
        if !words.iter().all(holds) {
            continue;
        }
        let heads = |p: &Part| p.heading.is_some_and(|h| all(&h.to_lowercase()));
        let mut found: Vec<&Part> = page.parts.iter().filter(|p| all(&p.index)).collect();
        found.sort_by_key(|p| !heads(p));
        let rank = if title.contains(&query) {
            0
        } else if found.first().is_some_and(|p| heads(p)) {
            1
        } else if !found.is_empty() {
            2
        } else {
            3
        };
        let places = found.iter().take(PLACES).map(|p| place(p, &words));
        hits.push((rank, i, places.collect()));
    }
    hits.sort_by_key(|h| h.0);
    hits.into_iter().map(|(_, i, places)| (i, places)).collect()
}

/// The line of the part with the most of the words.
fn place(part: &Part, words: &[&str]) -> Place {
    let said = |l: &&str| {
        let l = l.to_lowercase();
        words.iter().filter(|w| l.contains(**w)).count()
    };
    let lines = (part.text.lines()).filter(|l| {
        let l = l.trim_start();
        !(l.is_empty() || l.starts_with('#') || l.starts_with("```") || l.starts_with("</"))
    });
    // The first of the best: `max_by_key` gives the last.
    let line = lines.rev().max_by_key(said).unwrap_or("");
    let line = line.replace("<summary>", "").replace("</summary>", "");
    let plain: String = line.chars().filter(|c| !"`*|".contains(*c)).collect();
    Place {
        heading: part.heading,
        line: plain.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

#[cfg(test)]
mod tests {
    use super::{matches, GUIDE, PAGES};

    fn first(query: &str) -> &'static str {
        PAGES[matches(query)[0].0].0
    }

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
            .map(|(slug, ..)| slug.split('/').next().unwrap())
            .collect();
        embedded.dedup();
        assert_eq!(embedded, sections);
        assert_eq!(
            PAGES
                .iter()
                .filter(|(slug, ..)| *slug == "quickstart")
                .count(),
            1
        );
        let pages: Vec<_> = PAGES
            .iter()
            .filter_map(|(slug, ..)| slug.strip_prefix("guide/"))
            .collect();
        let chapters: Vec<_> = (nav["pages"].as_array().unwrap().iter())
            .filter_map(|s| s.as_str())
            .filter(|s| !s.starts_with("---"))
            .collect();
        assert_eq!(chapters, pages);
        for (i, page) in GUIDE.iter().enumerate() {
            assert_ne!(page.title, PAGES[i].0);
            assert!(!page.body.is_empty() && !page.body.starts_with("---"));
            assert!(!page.about.is_empty() && !page.section.is_empty());
        }
    }

    #[test]
    fn search_finds_the_place_and_defaults_to_reading_order() {
        let all: Vec<_> = matches("  ").into_iter().map(|(i, _)| i).collect();
        assert_eq!(all, (0..PAGES.len()).collect::<Vec<_>>());
        for (term, expected) in [
            ("Annotations", "guide/annotations"),
            ("no_hidden_read", "guide/checks"),
            ("Review markers", "guide/migrations"),
            ("Read Cedar", "guide/cedar"),
            // What people from other platforms look for.
            ("User", "guide/models"),
            ("user model", "guide/models"),
        ] {
            assert_eq!(first(term), expected, "{term}");
        }
        let (page, places) = &matches("@on_delete cascade")[0];
        assert_eq!(PAGES[*page].0, "guide/models");
        assert!(places[0].heading.is_some() && places[0].line.contains("on_delete"));
        assert!(matches("unlisted-topic-xyz").is_empty());
    }

    /// What Studio shows of a page: pictures of its own, folds that close,
    /// and links that lead somewhere.
    #[test]
    fn pages_name_pictures_and_pages_that_exist() {
        let docs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs");
        for page in GUIDE.iter() {
            let count = |what: &str| page.body.matches(what).count();
            assert_eq!(count("<details>"), count("</details>"), "{}", page.slug);
            for to in page.body.split("](").skip(1) {
                let to = to.split(')').next().unwrap();
                let path = to.split('#').next().unwrap();
                let Some(path) = path.strip_prefix('/') else {
                    continue;
                };
                let at = if path.starts_with("shots/") {
                    docs.join("public").join(path)
                } else {
                    let to = docs.join("content/docs").join(path);
                    if to.is_dir() {
                        to.join("index.mdx")
                    } else {
                        to.with_extension("mdx")
                    }
                };
                assert!(at.exists(), "{}: {to}", page.slug);
            }
        }
    }
}

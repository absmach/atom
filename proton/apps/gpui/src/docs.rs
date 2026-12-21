//! The same Markdown pages ship in Studio and in the Atom documentation site.
use gpui_kit::component::{
    input::{Input, InputEvent, InputState},
    notification::Notification,
    text::TextView,
    theme::ActiveTheme as _,
    WindowExt as _,
};
use gpui_kit::*;
use std::sync::LazyLock;

#[derive(Default)]
struct GuideWindow(Option<AnyWindowHandle>);
impl Global for GuideWindow {}

pub fn open(window: &mut Window, cx: &mut App) {
    if let Some(handle) = cx.default_global::<GuideWindow>().0 {
        if handle.update(cx, |_, w, _| w.activate_window()).is_ok() {
            return;
        }
    }

    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Atom and Proton · Product guide".into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::centered(None, size(px(1000.), px(740.)), cx)),
        window_min_size: Some(size(px(560.), px(340.))),
        app_id: Some("proton-studio".into()),
        ..Default::default()
    };
    match gpui_kit::open_window(options, cx, |w, cx| cx.new(|cx| Guide::new(w, cx))) {
        Ok((handle, _)) => cx.default_global::<GuideWindow>().0 = Some(handle),
        Err(e) => window.push_notification(Notification::error(format!("{e:#}")), cx),
    }
}

const PAGES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/guide.rs"));

struct Page {
    title: &'static str,
    body: &'static str,
    index: String,
}

static GUIDE: LazyLock<Vec<Page>> = LazyLock::new(|| {
    PAGES
        .iter()
        .map(|&(slug, source)| {
            let (meta, body) = source.split_once("\n---\n").unwrap_or(("", source));
            let title = meta
                .lines()
                .find_map(|l| l.strip_prefix("title: "))
                .unwrap_or(slug);
            Page {
                title,
                body: body.trim(),
                index: format!("{title}\n{body}").to_lowercase(),
            }
        })
        .collect()
});

// Require every word, even when one is in the title and another in a code sample.
fn matches(query: &str) -> Vec<usize> {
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

struct Guide {
    search: Entity<InputState>,
    hits: Vec<usize>,
    selected: usize,
    list: ScrollHandle,
    article: ScrollHandle,
    _events: Subscription,
}

impl Guide {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search all topics"));
        let events = cx.subscribe(&search, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Change => {
                this.hits = matches(&this.search.read(cx).value());
                this.select(0, cx);
            }
            InputEvent::PressEnter { .. } if !this.hits.is_empty() => {
                this.select((this.selected + 1) % this.hits.len(), cx);
            }
            _ => {}
        });
        search.update(cx, |s, cx| s.focus(window, cx));
        Self {
            search,
            hits: matches(""),
            selected: 0,
            list: ScrollHandle::new(),
            article: ScrollHandle::new(),
            _events: events,
        }
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.article.set_offset(Point::default());
        if !self.hits.is_empty() {
            self.list.scroll_to_item(index);
        }
        cx.notify();
    }
}

impl Render for Guide {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let topics = div()
            .id("topics")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.list)
            .children(self.hits.iter().enumerate().map(|(i, &page)| {
                let active = self.selected == i;
                div()
                    .id(("topic", page))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.secondary))
                    .bg(if active {
                        theme.secondary
                    } else {
                        theme.transparent
                    })
                    .text_color(if active { theme.link } else { theme.foreground })
                    .child(GUIDE[page].title)
                    .on_click(cx.listener(move |this, _, _, cx| this.select(i, cx)))
            }));
        let body = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .id("article")
            .overflow_y_scroll()
            .track_scroll(&self.article)
            .p_6();
        let article = match self.hits.get(self.selected) {
            Some(&i) => body
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .mb_4()
                        .child(GUIDE[i].title),
                )
                .child(TextView::markdown(("guide", i), GUIDE[i].body).selectable(true)),
            None => body.child("No matching topics. Try fewer words or clear the search."),
        };
        div()
            .size_full()
            .flex()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                div()
                    .w(px(244.))
                    .h_full()
                    .flex_shrink_0()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .bg(theme.title_bar)
                    .border_r_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Product guide"),
                    )
                    .child(Input::new(&self.search).cleanable(true))
                    .child(topics)
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("{} topics · Enter cycles results", self.hits.len())),
                    ),
            )
            .child(article)
    }
}

#[cfg(test)]
mod tests {
    use super::{matches, GUIDE, PAGES};

    #[test]
    fn studio_ships_the_site_guide_in_order() {
        let nav: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../docs/content/docs/guide/meta.json"
        ))
        .unwrap();
        let root: serde_json::Value =
            serde_json::from_str(include_str!("../../../../docs/content/docs/meta.json")).unwrap();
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

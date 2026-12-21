//! The same Markdown pages ship in Studio and in the Atom documentation site.
use gpui_kit::component::{
    input::{Input, InputEvent, InputState},
    notification::Notification,
    text::TextView,
    theme::ActiveTheme as _,
    WindowExt as _,
};
use gpui_kit::*;
use proton_studio::guide::{matches, GUIDE};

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

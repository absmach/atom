//! Look: the style, the device and the technology.

use super::BuildView;
use gpui_kit::component::{
    button::Button,
    input::{Editor, Input},
    theme::ActiveTheme as _,
    Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use proton_cli::ui::settings::{Settings, COLORS, DEVICES, STYLES, TECHNOLOGIES};

impl BuildView {
    /// Choices with what each is good for; one of them on.
    fn cards(
        &self,
        id: &'static str,
        of: &'static [(&'static str, &'static str)],
        now: &str,
        pick: fn(&mut Settings, String),
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let theme = cx.theme().clone();
        of.iter()
            .enumerate()
            .map(|(i, (name, says))| {
                let on = now == *name;
                div()
                    .id((id, i))
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(if on { theme.primary } else { theme.border })
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.secondary))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set(cx, |s| pick(s, name.to_string()));
                        this.refresh(window, cx);
                    }))
                    .child(div().when(on, |d| d.text_color(theme.primary)).child(*name))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(*says),
                    )
            })
            .collect()
    }

    pub fn look(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let s = self.settings.clone();
        let section = |title: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().font_weight(FontWeight::BOLD).child(title))
        };
        let styles = self.cards("style", &STYLES, &s.style, |s, v| s.style = v, cx);
        let made = self.cards(
            "technology",
            &TECHNOLOGIES,
            &s.technology,
            |s, v| s.technology = v,
            cx,
        );
        let colors = COLORS.iter().enumerate().map(|(i, c)| {
            let on = s.color == *c;
            let shade = u32::from_str_radix(&c[1..], 16).unwrap_or_default();
            div()
                .id(("color", i))
                .size(px(30.))
                .rounded_full()
                .border_2()
                .border_color(if on {
                    theme.foreground
                } else {
                    theme.background
                })
                .bg(rgb(shade))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set(cx, |s| s.color = c.to_string());
                    this.refresh(window, cx);
                }))
        });
        let colors: Vec<_> = colors.collect();
        let device = if s.device.is_empty() {
            DEVICES[0]
        } else {
            &s.device
        };
        let devices = DEVICES.map(|d| {
            let label = match d {
                "phone" => "A phone",
                _ => "A desktop",
            };
            crate::ui::chosen(Button::new(d), device == d, cx)
                .small()
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(cx, |s| s.device = d.to_string());
                }))
        });
        div()
            .id("ui-look")
            .size_full()
            .overflow_y_scroll()
            .child(
                self.page()
                    .children(
                        self.error
                            .clone()
                            .map(|e| div().text_color(theme.danger).child(e)),
                    )
                    .child(section("Style").children(styles))
                    .child(
                        section("Accent colour").child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .children(colors)
                                .child(div().w(px(120.)).child(Input::new(&self.color).small())),
                        ),
                    )
                    .child(
                        section("Designed first for")
                            .child(div().flex().gap_2().children(devices))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("It has to work on both."),
                            ),
                    )
                    .child(
                        section("Built with")
                            .children(made)
                            .child(Input::new(&self.technology)),
                    )
                    .child(
                        section("Notes for the agent")
                            .child(div().h(px(110.)).child(Editor::new(&self.notes).h_full())),
                    ),
            )
            .into_any_element()
    }
}

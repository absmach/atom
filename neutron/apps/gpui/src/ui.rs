//! Pieces the checks share: a decision trace, a table of records, a status
//! pill.

use gpui_kit::component::theme::{ActiveTheme as _, Theme};
use gpui_kit::{prelude::FluentBuilder as _, *};
use neutron_core::eval::{Ent, Trace, Val, World};

pub fn ent(e: &Ent) -> String {
    format!("{}#{}", e.model, e.id)
}

pub fn val(v: &Val) -> String {
    match v {
        Val::Null => "null".into(),
        Val::Bool(b) => b.to_string(),
        Val::Int(i) => i.to_string(),
        Val::Str(s) => format!("'{s}'"),
        Val::Ent(e) => ent(e),
        Val::List(l) => format!("[{}]", l.iter().map(ent).collect::<Vec<_>>().join(", ")),
        Val::Roles(r) => format!("[{}]", r.join(", ")),
    }
}

/// A tooltip for elements that are not buttons: `.tooltip(ui::tip("…"))`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
}

/// A small coloured label: allow, deny, proved, refuted, …
pub fn pill(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .px_1p5()
        .rounded_sm()
        .text_xs()
        .text_color(color)
        .border_1()
        .border_color(color.opacity(0.5))
        .child(text.into())
}

pub fn yes_no(theme: &Theme, allowed: bool) -> Div {
    if allowed {
        pill("allow", theme.success)
    } else {
        pill("deny", theme.danger)
    }
}

/// A decision trace as an indented tree: each step and whether it held.
pub fn trace(t: &Trace, cx: &App) -> AnyElement {
    fn rows(t: &Trace, depth: usize, theme: &Theme, out: &mut Vec<AnyElement>) {
        out.push(
            div()
                .flex()
                .gap_2()
                .pl(px(depth as f32 * 16.))
                .child(div().w(px(12.)).text_color(if t.value { theme.success } else { theme.danger }).child(if t.value { "✓" } else { "✗" }))
                .child(div().flex_1().min_w_0().when(!t.value, |d| d.text_color(theme.muted_foreground)).child(t.label.clone()))
                .into_any_element(),
        );
        for c in &t.children {
            rows(c, depth + 1, theme, out);
        }
    }
    let theme = cx.theme();
    let mut out = Vec::new();
    rows(t, 0, theme, &mut out);
    div()
        .flex()
        .flex_col()
        .font_family(theme.mono_font_family.clone())
        .text_xs()
        .children(out)
        .into_any_element()
}

/// The records of a world, one block per model; values that differ from
/// `before` are marked.
pub fn world(w: &World, before: Option<&World>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let mono = theme.mono_font_family.clone();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .font_family(mono)
        .text_xs()
        .children(w.records.iter().flat_map(|(model, recs)| {
            recs.iter().map(move |(id, rec)| (model, id, rec))
        }).map(|(model, id, rec)| {
            let old = before.and_then(|b| b.records.get(model)?.get(id));
            div()
                .flex()
                .flex_wrap()
                .gap_x_3()
                .child(div().font_weight(FontWeight::BOLD).child(format!("{model}#{id}")))
                .children(rec.iter().map(|(k, v)| {
                    let changed = old.is_some_and(|o| o.get(k) != Some(v));
                    div()
                        .when(changed, |d| d.text_color(theme.warning))
                        .child(format!("{k}={}", val(v)))
                }))
        }))
        .into_any_element()
}

pub fn heading(s: impl Into<SharedString>) -> Div {
    div().mt_3().mb_1().font_weight(FontWeight::BOLD).child(s.into())
}

/// SQL as it reads best: coloured (keywords, strings, parameters, comments)
/// and, for a query, laid out one clause per line. Scripts and DDL keep the
/// lines they were written with.
pub fn sql(text: &str, query: bool, cx: &App) -> Div {
    use neutron_core::sql::{self, SqlToken};
    let theme = cx.theme();
    let text = if query { sql::pretty(text) } else { text.to_string() };
    let styles: Vec<_> = sql::highlight(&text)
        .into_iter()
        .map(|(range, token)| {
            let color = match token {
                SqlToken::Keyword => theme.blue,
                SqlToken::Text => theme.success,
                SqlToken::Param => theme.warning,
                SqlToken::Comment => theme.muted_foreground,
            };
            let bold = (token == SqlToken::Keyword).then_some(FontWeight::SEMIBOLD);
            (range, HighlightStyle { color: Some(color), font_weight: bold, ..Default::default() })
        })
        .collect();
    div()
        .p_2()
        .rounded_md()
        .bg(theme.secondary)
        .font_family(theme.mono_font_family.clone())
        .text_xs()
        .child(StyledText::new(text).with_highlights(styles))
}

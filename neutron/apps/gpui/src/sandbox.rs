//! The SQLite sandbox: a query against the project's tables (from
//! migrations/sqlite when there are any) and the fixtures of
//! access.tests.toml, in a fresh database each time.

use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Editor, EditorState},
    theme::ActiveTheme as _,
    Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use neutron_cli::sandbox::Sandbox;
use neutron_core::sql::Dialect;

actions!(sandbox, [Run]);

pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("ctrl-enter", Run, Some("Sandbox"))]);
}

type Rows = (Vec<String>, Vec<Vec<String>>);

pub struct SandboxView {
    workspace: Entity<Workspace>,
    editor: Entity<EditorState>,
    result: Option<Result<Rows, String>>,
}

impl SandboxView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            let mut e = EditorState::new(window, cx).soft_wrap(false);
            e.set_value("SELECT * FROM project", window, cx);
            e
        });
        Self {
            workspace,
            editor,
            result: None,
        }
    }

    /// Put a statement in the editor, ready to run.
    pub fn set_query(&mut self, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| e.set_value(sql, window, cx));
        self.result = None;
        cx.notify();
    }

    fn run(&mut self, _: &Run, _: &mut Window, cx: &mut Context<Self>) {
        let q = self.editor.read(cx).value().to_string();
        let ws = self.workspace.read(cx);
        let result = (|| {
            let p = ws.project.as_ref().ok_or("the project could not be read")?;
            let s = p.schema.as_ref().ok_or("the sources do not compile")?;
            let run = || -> anyhow::Result<Rows> {
                let (ddl, _) = neutron_cli::migrations::tables_sql(&ws.dir, s, Dialect::Sqlite)?;
                let sb = Sandbox::with_tables(&ddl)?;
                if let Some(suite) = &p.suite {
                    sb.load(s, suite)?;
                }
                sb.query(&q)
            };
            run().map_err(|e| format!("{e:#}"))
        })();
        self.result = Some(result.map_err(|e: String| e));
        cx.notify();
    }
}

/// A filter as a SQLite statement with sample parameters, to edit and run.
pub fn sample(model: &str, target: &str, sql: &str) -> String {
    format!(
        "-- {model} {target} (edit the parameters)\n{}",
        sql.replace(":caller_kind", "'user'")
            .replace(":caller", "10")
            .replace(":tenant", "1")
            .replace(":now", "1700000000")
    )
}

/// [`sample`], with every `:role_*` parameter false (the statement then
/// runs as written; set the caller's roles to true to try them).
pub fn sample_without_roles(model: &str, target: &str, sql: &str, falsy: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut rest = sql;
    let mut roles = Vec::new();
    while let Some(i) = rest.find(":role_") {
        out.push_str(&rest[..i]);
        let name_len = rest[i + 6..].find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len() - i - 6);
        roles.push(rest[i + 6..i + 6 + name_len].to_string());
        out.push_str(falsy);
        rest = &rest[i + 6 + name_len..];
    }
    out.push_str(rest);
    roles.sort();
    roles.dedup();
    let note = if roles.is_empty() { String::new() } else { format!("-- roles taken as not held: {}\n", roles.join(", ")) };
    format!("{note}{}", sample(model, target, &out))
}

impl Render for SandboxView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let cell = |s: String| {
            div()
                .w(px(150.))
                .flex_shrink_0()
                .px_2()
                .py_0p5()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(s)
        };
        div()
            .key_context("Sandbox")
            .on_action(cx.listener(Self::run))
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().font_weight(FontWeight::BOLD).child("SQLite sandbox"))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(
                        "tables from migrations/sqlite when there are any, with the fixtures of access.tests.toml; fresh for each query",
                    ))
                    .child(div().flex_1())
                    .child(Button::new("run").primary().small().label("Run (Ctrl+Enter)").on_click(
                        cx.listener(|this, _, window, cx| this.run(&Run, window, cx)),
                    )),
            )
            .child(div().h(px(110.)).child(Editor::new(&self.editor).h_full()))
            .map(|d| match &self.result {
                None => d,
                Some(Err(e)) => d.child(div().text_sm().text_color(theme.danger).child(e.clone())),
                Some(Ok((cols, rows))) => d.child(
                    div()
                        .id("rows")
                        .flex_1()
                        .min_h_0()
                        .overflow_scroll()
                        .font_family(mono.clone())
                        .text_xs()
                        .child(
                            div()
                                .flex()
                                .bg(theme.secondary)
                                .font_weight(FontWeight::BOLD)
                                .children(cols.iter().map(|c| cell(c.clone()))),
                        )
                        .children(rows.iter().map(|r| {
                            div()
                                .flex()
                                .border_t_1()
                                .border_color(theme.border)
                                .children(r.iter().map(|v| cell(v.clone())))
                        }))
                        .when(rows.is_empty(), |d| {
                            d.child(div().p_2().text_color(theme.muted_foreground).child("no rows"))
                        }),
                ),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::sample_without_roles;

    #[test]
    fn samples_take_roles_as_not_held() {
        let s = sample_without_roles("Booking", "read", "WHERE (t.b = :tenant) AND (:role_customer = 1 OR :role_staff = 1)", "0");
        assert!(s.starts_with("-- roles taken as not held: customer, staff\n-- Booking read"), "{s}");
        assert!(s.ends_with("WHERE (t.b = 1) AND (0 = 1 OR 0 = 1)"), "{s}");
    }
}

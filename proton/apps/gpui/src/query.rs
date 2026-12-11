//! The query box of the SQL view: one editor for the sandbox (the test
//! fixtures in a fresh SQLite database) and the connected database. Ctrl+Enter
//! runs it; completion offers SQL keywords and the tables and columns of the
//! schema version picked in the sidebar.

use crate::database::DatabaseView;
use crate::db::Rows;
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{CompletionProvider, Editor, EditorState, InputEvent, Rope},
    theme::ActiveTheme as _,
    Disableable as _, Selectable as _, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use lsp_types::{CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse};
use std::cell::RefCell;
use std::rc::Rc;

const KEYWORDS: &[&str] = &[
    "SELECT", "FROM", "WHERE", "AND", "OR", "NOT", "IN", "IS", "NULL", "EXISTS", "JOIN", "LEFT",
    "INNER", "ON", "AS", "GROUP", "BY", "ORDER", "HAVING", "LIMIT", "OFFSET", "DISTINCT", "COUNT",
    "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "CASE", "WHEN", "THEN", "ELSE", "END",
    "LIKE", "BETWEEN", "ASC", "DESC", "UNION", "WITH",
];

/// Completes the word before the cursor from SQL keywords and the schema's
/// table and column names.
struct SqlCompletion {
    names: Rc<RefCell<Vec<String>>>,
}

/// The keywords and names that complete the word before `offset`; each
/// replaces the whole word.
fn matches(text: &Rope, offset: usize, names: &[String]) -> Vec<CompletionItem> {
    let (prefix, range) = crate::syntax::word_before(text, offset);
    let prefix = prefix.as_str();
    if prefix.is_empty() {
        return Vec::new();
    }
    let p = prefix.to_lowercase();
    let item = |label: &str, kind| crate::syntax::completion(label, kind, range);
    names
        .iter()
        .filter(|n| n.to_lowercase().starts_with(&p) && n.as_str() != prefix)
        .map(|n| item(n, CompletionItemKind::FIELD))
        .chain(
            KEYWORDS
                .iter()
                .filter(|k| k.to_lowercase().starts_with(&p) && !k.eq_ignore_ascii_case(prefix))
                .map(|k| item(k, CompletionItemKind::KEYWORD)),
        )
        .collect()
}

impl CompletionProvider for SqlCompletion {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _: CompletionContext,
        _: &mut Window,
        _: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let items = matches(text, offset, &self.names.borrow());
        Task::ready(Ok(CompletionResponse::Array(items)))
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        !new_text.is_empty() && new_text.chars().all(|c| c.is_alphanumeric() || c == '_')
    }
}

pub struct QueryView {
    workspace: Entity<Workspace>,
    database: Entity<DatabaseView>,
    editor: Entity<EditorState>,
    names: Rc<RefCell<Vec<String>>>,
    on_database: bool,
    result: Option<Result<Rows, String>>,
    running: bool,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl QueryView {
    pub fn new(
        workspace: Entity<Workspace>,
        database: Entity<DatabaseView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let names = Rc::new(RefCell::new(Vec::new()));
        let editor = cx.new(|cx| {
            let mut e = EditorState::new(window, cx).soft_wrap(false);
            crate::syntax::install(&mut e, "sql", cx);
            e.set_value("-- Ctrl+Enter runs the query\nSELECT 1", window, cx);
            e.lsp_mut().completion_provider = Some(Rc::new(SqlCompletion {
                names: names.clone(),
            }));
            e
        });
        let subs = vec![
            cx.subscribe(&editor, |this, _, ev: &InputEvent, cx| {
                if let InputEvent::PressEnter {
                    secondary: true, ..
                } = ev
                {
                    this.run(cx);
                }
            }),
            cx.observe(&database, |this, db, cx| {
                // Back to the sandbox when the database goes away.
                if this.on_database && db.read(cx).conn().is_none() {
                    this.on_database = false;
                }
                cx.notify();
            }),
        ];
        Self {
            workspace,
            database,
            editor,
            names,
            on_database: false,
            result: None,
            running: false,
            _task: None,
            _subs: subs,
        }
    }

    /// The names completion offers, from the schema version in view.
    pub fn set_names(&mut self, names: Vec<String>) {
        *self.names.borrow_mut() = names;
    }

    /// Put a statement in the editor, to read, edit and run.
    pub fn set_query(&mut self, sql: String, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| e.set_value(sql, window, cx));
        self.result = None;
        cx.notify();
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let q = self.editor.read(cx).value().to_string();
        if self.on_database {
            let Some(conn) = self.database.read(cx).conn() else {
                return;
            };
            self.running = true;
            let job = cx.background_spawn(async move {
                let mut c = conn
                    .lock()
                    .map_err(|_| "the connection broke".to_string())?;
                c.query(&q).map_err(|e| format!("{e:#}"))
            });
            self._task = Some(cx.spawn(async move |this, cx| {
                let r = job.await;
                let _ = this.update(cx, |v, cx| {
                    v.running = false;
                    v.result = Some(r);
                    cx.notify();
                });
            }));
        } else {
            let ws = self.workspace.read(cx);
            self.result = Some(match &ws.project {
                Some(p) => crate::sandbox::run(&ws.dir, p, &q),
                None => Err("the project could not be read".into()),
            });
        }
        cx.notify();
    }
}

/// Rows as a table of fixed-width cells.
fn rows_table(rows: &Rows, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let cell = |s: &String| {
        div()
            .w(px(150.))
            .flex_shrink_0()
            .px_2()
            .py_0p5()
            .overflow_hidden()
            .whitespace_nowrap()
            .child(s.clone())
    };
    div()
        .id("rows")
        .max_h(px(360.))
        .overflow_scroll()
        .font_family(theme.mono_font_family.clone())
        .text_xs()
        .child(
            div()
                .flex()
                .bg(theme.secondary)
                .font_weight(FontWeight::BOLD)
                .children(rows.0.iter().map(cell)),
        )
        .children(rows.1.iter().map(|r| {
            div()
                .flex()
                .border_t_1()
                .border_color(theme.border)
                .children(r.iter().map(cell))
        }))
        .when(rows.1.is_empty(), |d| {
            d.child(
                div()
                    .p_2()
                    .text_color(theme.muted_foreground)
                    .child("no rows"),
            )
        })
        .into_any_element()
}

impl Render for QueryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let connected = self.database.read(cx).conn().is_some();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().mr_2().font_weight(FontWeight::BOLD).child("Query"))
                    .child(
                        Button::new("on-sandbox")
                            .tooltip("Run on the test fixtures, in a fresh SQLite database")
                            .xsmall()
                            .ghost()
                            .label("Sandbox")
                            .selected(!self.on_database)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.on_database = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("on-database")
                            .tooltip("Run on the connected database")
                            .xsmall()
                            .ghost()
                            .label(if connected {
                                "Database"
                            } else {
                                "Database (not connected)"
                            })
                            .selected(self.on_database)
                            .disabled(!connected)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.on_database = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .ml_2()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(if self.on_database {
                                "the connected database"
                            } else {
                                "the test fixtures in a fresh SQLite database"
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("run")
                            .tooltip("Run the query (Ctrl+Enter)")
                            .small()
                            .primary()
                            .label("Run  Ctrl+Enter")
                            .disabled(self.running)
                            .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
                    ),
            )
            .child(div().h(px(150.)).child(Editor::new(&self.editor).h_full()))
            .map(|d| match &self.result {
                Some(Ok(rows)) => d.child(rows_table(rows, cx)),
                Some(Err(e)) => d.child(div().text_sm().text_color(theme.danger).child(e.clone())),
                None => d,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{matches, Rope};
    use gpui_kit::component::input::RopeExt as _;

    fn labels(text: &str, names: &[String]) -> Vec<String> {
        let text = Rope::from(text);
        matches(&text, text.len(), names)
            .into_iter()
            .map(|i| i.label)
            .collect()
    }

    #[test]
    fn completes_the_word_before_the_cursor() {
        let names = vec![
            "project".to_string(),
            "project_member".to_string(),
            "status".to_string(),
        ];
        assert_eq!(
            labels("SELECT * FROM proj", &names),
            ["project", "project_member"]
        );
        assert_eq!(labels("SELECT * FROM t wh", &names), ["WHERE", "WHEN"]);
        assert!(labels("SELECT ", &names).is_empty());
    }

    /// The whole word is replaced, even when the menu opened partway into it.
    #[test]
    fn a_completion_replaces_the_whole_word() {
        let text = Rope::from("SELECT * FROM proj");
        let items = matches(&text, text.len(), &["project".to_string()]);
        let Some(lsp_types::CompletionTextEdit::Edit(e)) = &items[0].text_edit else {
            panic!("{items:?}")
        };
        assert_eq!(
            text.position_to_offset(&e.range.start),
            "SELECT * FROM ".len()
        );
        assert_eq!(e.new_text, "project");
    }
}

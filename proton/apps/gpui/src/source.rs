//! The project's inputs, edited in place: pick a file by role, edit it,
//! save with Ctrl+S. Problems from the last compile are listed below.

use crate::workspace::{InputFile, Workspace, WorkspaceEvent};
use gpui_kit::base::input::Position;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    input::{Editor, EditorState, InputEvent},
    select::{Select, SelectEvent, SelectState},
    theme::ActiveTheme as _,
    Disableable as _, IndexPath,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::cell::RefCell;
use std::rc::Rc;

actions!(source, [Save]);

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-s", Save, Some("Source")),
        KeyBinding::new("cmd-s", Save, Some("Source")),
    ]);
}

pub struct SourceView {
    workspace: Entity<Workspace>,
    files: Vec<InputFile>,
    current: usize,
    /// The text as last loaded or saved, to tell unsaved edits.
    saved: String,
    dirty: bool,
    /// Read-only while the agent runs, so its edits and ours do not collide.
    locked: bool,
    message: SharedString,
    select: Entity<SelectState<Vec<SharedString>>>,
    editor: Entity<EditorState>,
    /// What completion offers besides Cedar's own words.
    names: Rc<RefCell<Vec<String>>>,
    /// The open file is Cedar, so completion offers Cedar.
    cedar: Rc<std::cell::Cell<bool>>,
    _subs: Vec<Subscription>,
}

impl SourceView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let files = workspace.read(cx).inputs();
        let labels: Vec<SharedString> = files.iter().map(|f| f.label.clone().into()).collect();
        let select = cx.new(|cx| SelectState::new(labels, Some(IndexPath::new(0)), window, cx));
        let names = Rc::new(RefCell::new(Vec::new()));
        let cedar = Rc::new(std::cell::Cell::new(true));
        let editor = cx.new(|cx| {
            let mut e = EditorState::new(window, cx).soft_wrap(false);
            crate::syntax::install(&mut e, "cedar", cx);
            e.lsp_mut().completion_provider = Some(Rc::new(crate::syntax::CedarCompletion {
                names: names.clone(),
                cedar: cedar.clone(),
            }));
            e
        });
        let subs = vec![
            cx.subscribe_in(
                &select,
                window,
                |this, _, ev: &SelectEvent<Vec<SharedString>>, window, cx| {
                    let SelectEvent::Confirm(Some(label)) = ev else {
                        return;
                    };
                    if let Some(i) = this.files.iter().position(|f| f.label == label.as_ref()) {
                        this.open(i, window, cx);
                    }
                },
            ),
            cx.subscribe_in(&editor, window, |this, editor, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    this.dirty = editor.read(cx).value().as_ref() != this.saved;
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &workspace,
                window,
                |this, _, ev: &WorkspaceEvent, window, cx| {
                    if matches!(ev, WorkspaceEvent::Reloaded) {
                        this.refresh(window, cx);
                    }
                },
            ),
        ];
        let mut view = Self {
            workspace,
            files,
            current: 0,
            saved: String::new(),
            dirty: false,
            locked: false,
            message: "".into(),
            select,
            editor,
            names,
            cedar,
            _subs: subs,
        };
        view.open(0, window, cx);
        view
    }

    fn open(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty && i != self.current {
            self.message = "save first to switch files".into();
            cx.notify();
            return;
        }
        let Some(f) = self.files.get(i) else { return };
        self.current = i;
        self.saved = f.text.clone();
        self.dirty = false;
        self.message = "".into();
        let text = f.text.clone();
        let lang = crate::syntax::language_of(&f.name);
        self.cedar.set(lang == "cedar");
        self.editor.update(cx, |e, cx| {
            e.set_highlighter(lang, cx);
            e.set_value(text, window, cx);
        });
        self.update_names(cx);
        cx.notify();
    }

    /// Completion offers the models, fields and roles of the last compile.
    fn update_names(&mut self, cx: &App) {
        if let Some(s) = self
            .workspace
            .read(cx)
            .project
            .as_ref()
            .and_then(|p| p.schema.as_ref())
        {
            *self.names.borrow_mut() = crate::syntax::names(s);
        }
    }

    /// After a reload: new file list; the open file follows the disk unless
    /// it has unsaved edits.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A new app just appeared: open its schema.
        let had_schema = self.files.iter().any(|f| f.name.ends_with(".cedarschema"));
        let name = self
            .files
            .get(self.current)
            .filter(|_| had_schema)
            .map(|f| f.name.clone());
        self.files = self.workspace.read(cx).inputs();
        self.update_names(cx);
        let labels: Vec<SharedString> = self.files.iter().map(|f| f.label.clone().into()).collect();
        self.current = name
            .and_then(|n| self.files.iter().position(|f| f.name == n))
            .unwrap_or(0);
        let current = self.current;
        self.select.update(cx, |s, cx| {
            s.set_items(labels, window, cx);
            s.set_selected_index(Some(IndexPath::new(current)), window, cx);
        });
        if let Some(f) = self.files.get(self.current) {
            if !self.dirty && f.text != self.saved {
                self.saved = f.text.clone();
                let text = f.text.clone();
                self.editor
                    .update(cx, |e, cx| e.set_value(text, window, cx));
            }
        }
        cx.notify();
    }

    /// Show where `entity <name>` is declared, switching files if needed.
    pub fn reveal(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.files.iter().enumerate().find_map(|(i, f)| {
            if !f.name.ends_with(".cedarschema") {
                return None;
            }
            f.text
                .lines()
                .position(|l| {
                    let mut words = l.split(|c: char| !(c.is_alphanumeric() || c == '_'));
                    words.any(|w| w == "entity")
                        && l.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                            .any(|w| w == name)
                })
                .map(|line| (i, line))
        });
        let Some((i, line)) = found else { return };
        if i != self.current {
            self.open(i, window, cx);
            if self.current != i {
                return;
            }
            self.select.update(cx, |s, cx| {
                s.set_selected_index(Some(IndexPath::new(i)), window, cx)
            });
        }
        self.editor.update(cx, |e, cx| {
            e.set_cursor_position(Position::new(line as u32, 0), window, cx)
        });
    }

    pub fn set_locked(&mut self, locked: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Save unsaved edits first, so the agent starts from them.
        if locked && self.dirty {
            self.save(&Save, window, cx);
        }
        self.locked = locked;
        self.editor.update(cx, |e, cx| e.set_readonly(locked, cx));
        cx.notify();
    }

    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        let Some(f) = self.files.get(self.current) else {
            return;
        };
        let text = self.editor.read(cx).value().to_string();
        match self.workspace.read(cx).save(&f.name, &text) {
            Ok(()) => {
                self.saved = text;
                self.dirty = false;
                self.message = "saved".into();
            }
            Err(e) => self.message = format!("cannot save: {e}").into(),
        }
        cx.notify();
    }
}

impl Render for SourceView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let name = self
            .files
            .get(self.current)
            .map(|f| f.name.clone())
            .unwrap_or_default();
        let diags = self
            .workspace
            .read(cx)
            .project
            .as_ref()
            .map(|p| p.diagnostics.clone())
            .unwrap_or_default();
        div()
            .key_context("Source")
            .on_action(cx.listener(Self::save))
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .bg(theme.sidebar)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(220.)).child(Select::new(&self.select)))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(name),
                    )
                    .when(self.dirty, |d| {
                        d.child(div().text_sm().text_color(theme.warning).child("unsaved"))
                    })
                    .when(self.locked, |d| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(theme.warning)
                                .child("read-only while the agent runs"),
                        )
                    })
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(self.message.clone()),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("save")
                            .tooltip("Save this file (Ctrl+S)")
                            .primary()
                            .label("Save (Ctrl+S)")
                            .disabled(!self.dirty || self.locked)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save(&Save, window, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(Editor::new(&self.editor).h_full()),
            )
            .child(
                div()
                    .id("problems")
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .when(diags.is_empty(), |d| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(theme.success)
                                .child("● no problems"),
                        )
                    })
                    .children(diags.into_iter().map(|d| {
                        div()
                            .py_1()
                            .border_t_1()
                            .border_color(theme.border)
                            .text_sm()
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(div().text_color(theme.danger).child(d.code))
                                    .child(d.message.clone()),
                            )
                            .when_some(d.file.clone().or(d.path.clone()), |el, at| {
                                let at = format!("{at} {}", d.path.clone().unwrap_or_default());
                                el.child(
                                    div().text_sm().text_color(theme.muted_foreground).child(at),
                                )
                            })
                            .when_some(d.help.clone(), |el, h| {
                                el.child(div().text_sm().child(format!("help: {h}")))
                            })
                    })),
            )
    }
}
